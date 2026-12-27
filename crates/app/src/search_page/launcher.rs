//! The shortcut uses the full notch. Scopes belong to this visit only.
use super::*;
use pixo_search::{engine::SearchPlan, launcher::Kind};
use pixo_ui::{stop, EditStyle, Paint};

type Row = (String, String, Action);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    All,
    Apps,
    Files,
    Folders,
}

impl Scope {
    const ORDER: [Self; 4] = [Self::All, Self::Apps, Self::Files, Self::Folders];

    pub(super) fn kind(self) -> Option<Kind> {
        match self {
            Self::All => None,
            Self::Apps => Some(Kind::App),
            Self::Files => Some(Kind::File),
            Self::Folders => Some(Kind::Folder),
        }
    }

    pub(super) fn accepts(self, e: &Entry) -> bool {
        self.kind().is_none_or(|kind| e.kind == kind)
    }

    pub(super) fn starters(self, source: &[Entry], hidden: &[String], recent: bool) -> Vec<Entry> {
        source
            .iter()
            .filter(|e| {
                self.accepts(e)
                    && (recent || e.detail.as_deref() != Some("Recent"))
                    && !hidden.contains(&e.target)
            })
            .take(32)
            .cloned()
            .collect()
    }
}

/// Merge before capping the list. An exact match on another drive must not
/// disappear behind 30 partial matches from the Start menu and Recent.
pub(super) fn matches(plan: &SearchPlan, scope: Scope, rows: &mut Vec<Row>) -> usize {
    let mut hits: Vec<_> = plan
        .entries
        .iter()
        .map(|(e, score)| (e, score))
        .chain(plan.files.iter().map(|(e, score, _)| (e, score)))
        .filter(|(e, _)| scope.accepts(e))
        .collect();
    hits.sort_by(|a, b| b.1.total_cmp(a.1));
    let mut leading = 0;
    for (e, score) in hits {
        if rows.iter().any(|(_, _, a)| matches!(a, Action::Open(old) if old.target.eq_ignore_ascii_case(&e.target))) {
            continue;
        }
        rows.push((e.name.clone(), t(e.kind.name()), Action::Open(e.clone())));
        // Keep the first screen of direct hits together. Window titles,
        // clipboard text and notes may also happen to contain the query.
        if *score >= pixo_search::launcher::DIRECT_HIT && rows.len() <= 4 {
            leading = rows.len();
        }
        if rows.len() >= 30 {
            break;
        }
    }
    leading
}

impl SearchPage {
    pub(super) fn launcher_header(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> (bool, bool) {
        let th = cx.th;
        let field = id("search.query");
        let tint = th.pills.unwrap_or(th.accent).mix(th.ink, 0.26);
        let track = rect(r.x, r.bottom() - 24., r.w, 24.);
        let picked = tab_segment(
            ui,
            th,
            id("launcher.scope"),
            track,
            &[&t("All"), &t("Apps"), &t("Files"), &t("Folders")],
            self.scope as usize,
        );
        let hotkey = (cx.current && !cx.menu.is_open())
            .then(|| (0..4).find(|i| ui.take_key(49 + *i as u16, true, false)))
            .flatten();
        if let Some(next) = picked
            .or(hotkey)
            .map(|i| Scope::ORDER[i])
            .filter(|s| *s != self.scope)
        {
            self.scope = next;
            self.pending_submit = false;
            self.armed_reminder = None;
            self.selected = 0;
            self.first = 0;
            self.recall = None;
            self.error = false;
            if let Some(idx) = &mut self.index {
                idx.starter_source = None;
                if !self.query.is_empty() {
                    idx.gen = idx.engine.query_kind(&self.query, next.kind());
                }
            }
            ui.set_focus(field);
            ui.animate();
        }

        let bar = rect(r.x, r.y - 3., r.w, 36.);
        let exit = rect(bar.right() - 37., bar.y + 3., 37., 30.);
        let close = row_button(ui, th, id("launcher.close"), exit);
        ui.cv.text("Esc", exit, &th.text_dim(11.).center().middle());
        if close.clicked {
            self.pending_submit = false;
            cx.cmds.push(Cmd::Close);
            return (false, false);
        }
        let input = rect(bar.x, bar.y, exit.x - bar.x - 3., bar.h);
        fill_shape(
            ui,
            th,
            input,
            12.,
            Paint::horizontal(&[
                stop(0., tint.a(0.12)),
                stop(0.4, th.ink.a(0.06)),
                stop(1., th.ink.a(0.04)),
            ]),
        );
        pixo_kit::stroke_shape(ui, th, input.inset(0.5), 12., tint.a(0.24), 1.);
        let open = rect(input.right() - 35., bar.y + 3., 32., 30.);
        fill_shape(ui, th, open, 9., tint.a(0.16));
        let submit = pixo_kit::circle_button(ui, th, id("search.submit"), open, "\u{E751}", 14.);
        ui.tip(&submit, open, &t("Open"));

        let before = self.query.len();
        let clear = rect(open.x - 26., bar.y + 5., 24., 26.);
        let right = if before > 0 { clear.x } else { open.x - 4. };
        let edit = rect(input.x + 41., bar.y, right - input.x - 41., bar.h);
        let hint = t(match self.scope {
            Scope::All => "Apps, files, settings, the web",
            Scope::Apps => "Apps",
            Scope::Files => "Files",
            Scope::Folders => "Folders",
        });
        let mut style = EditStyle::new(th.text(15.)).placeholder(&hint);
        style.placeholder_color = th.dim;
        style.selection = tint.a(0.4);
        style.caret = tint;
        let result = ui.edit(field, edit, &mut self.query, &style);
        if result.gained_focus {
            cx.cmds
                .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        }
        let mut changed = result.changed;
        if before > 0 {
            let hit = pixo_kit::circle_button(ui, th, id("launcher.clear"), clear, "\u{E711}", 10.);
            ui.tip(&hit, clear, &t("Clear"));
            if hit.clicked {
                self.query.clear();
                changed = true;
                *ui.edit_state(field) = Default::default();
                ui.set_focus(field);
                ui.animate();
            }
        }
        let area = rect(input.x - 1., bar.y, 42., bar.h);
        if cx.settings.notch_face {
            let hit = ui.interact(id("search.face"), crate::face::bounds(area));
            if std::mem::take(&mut self.smile_on_open) {
                self.face.react("Done", ui.st.time);
            }
            if changed {
                self.face.typed(before, &self.query, ui.st.time);
            }
            let pending = self.file_search_pending();
            self.face.file_search(pending, ui.st.time);
            self.face.interact(ui, &hit);
            let now = pixo_core::time::local_now();
            let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
            crate::face::draw(ui, th, area, false, 0., hat, &self.face);
        } else {
            ui.cv.text(
                "\u{E721}",
                area,
                &th.icon(15.).color(tint).center().middle(),
            );
        }
        (changed, submit.clicked || result.submitted)
    }

    pub(super) fn launcher_grid(
        &mut self,
        ui: &mut Ui,
        cx: &Cx,
        mut body: Rect,
        rows: &[Row],
        pick: &mut Option<usize>,
        options: &mut Option<usize>,
        split: bool,
        undo: bool,
    ) {
        let th = cx.th;
        let footer = rect(body.x, body.bottom() - 19., body.w, 19.);
        body.h -= 23.;
        if !split {
            let bar = rect(body.x + 4., body.y, body.w - 8., 19.);
            let title = if rows[self.selected / 8 * 8..]
                .iter()
                .all(|r| matches!(r.2, Action::Recent))
            {
                "Recent"
            } else {
                "Quick access"
            };
            ui.cv.text(
                &t(title),
                bar,
                &th.text_dim(10.5).semibold().middle().trim(),
            );
            if rows.len() > 8 {
                let start = self.selected / 8 * 8;
                let count = format!(
                    "{}–{} / {}",
                    start + 1,
                    rows.len().min(start + 8),
                    rows.len()
                );
                ui.cv
                    .text(&count, bar, &th.text_dim(10.).tabular().middle().right());
            }
            body.y += 21.;
            body.h -= 21.;
        }
        self.compact_grid(ui, th, body, rows, pick, options);
        let help = if split && self.desktop.active {
            "Ctrl+D  Quick access    F5  Refresh    Shift+F10  Actions"
        } else if undo {
            "Ctrl+Z  Restore to Frequent       ↑ ↓  Select       Enter  Open"
        } else if cx.settings.ai_chat {
            "Tab  Ask AI      ↑ ↓  Select      Enter  Open      Esc  Back"
        } else {
            "↑ ↓  Select       Enter  Open       Esc  Close"
        };
        ui.cv.text(
            &t(help),
            footer,
            &th.text_dim(10.5).center().middle().trim(),
        );
    }
}

// The offscreen renderer has no index. Keep sample data independent of the PC.
pub(super) fn sample(query: &str, scope: Scope) -> Vec<Row> {
    if query.is_empty() && scope == Scope::All {
        return [
            ("Calculator", "\u{E8EF}"),
            ("File Explorer", "\u{E8B7}"),
            ("Terminal", "\u{E756}"),
            ("Settings", "\u{E713}"),
            ("Music", "\u{E8D6}"),
            ("Calendar", "\u{E787}"),
            ("Photos", "\u{E91B}"),
            ("Mail", "\u{E715}"),
        ]
        .into_iter()
        .map(|(name, glyph)| (name.into(), t("App"), Action::Preview(glyph)))
        .collect();
    }
    [
        ("Studio.pdf", Kind::File, "4.2 MB · 18 Dec", "Projects"),
        ("Studio", Kind::Folder, "Documents", "Documents"),
        ("Studio notes.txt", Kind::File, "12 KB · 17 Dec", "Notes"),
        ("Studio.jpg", Kind::File, "1.4 MB · 16 Dec", "Pictures"),
    ]
    .into_iter()
    .map(|(name, kind, detail, directory)| {
        Entry::new(name, format!(r"C:\{directory}\{name}"), kind, Some(detail))
    })
    .filter(|e| scope.accepts(e))
    .map(|e| (e.name.clone(), t(e.kind.name()), Action::Open(e)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_hit_across_drives_beats_partial_matches_and_duplicate_paths() {
        let mut plan = SearchPlan::default();
        plan.entries = (0..35)
            .map(|i| {
                (
                    Entry::new(format!("Studio {i}"), format!("app{i}"), Kind::App, None),
                    400.,
                )
            })
            .collect();
        for path in [
            r"D:\music\Studio.pdf",
            r"d:\MUSIC\studio.pdf",
            r"D:\work\Studio.pdf",
        ] {
            plan.files.push((
                Entry::new("Studio.pdf", path, Kind::File, None),
                2000.,
                Default::default(),
            ));
        }
        let mut rows = Vec::new();
        matches(&plan, Scope::All, &mut rows);
        assert_eq!(rows.len(), 30);
        assert_eq!(rows[0].0, "Studio.pdf");
        assert_eq!(rows[1].0, "Studio.pdf");
        assert_eq!(rows[2].0, "Studio 0");
        rows.clear();
        matches(&plan, Scope::Files, &mut rows);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn launcher_scope_shortcuts_wheel_and_escape_leave_normal_query_untouched() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(440, 272, 1.).unwrap();
        let mut page = SearchPage::default();
        page.query = "regular".into();
        let th = pixo_kit::Theme::for_key("neon", 16);
        let mut cx = Cx {
            settings: &mut Default::default(),
            th: &th,
            menu: &mut Default::default(),
            cmds: &mut vec![],
            current: true,
        };
        page.launch_search(&mut cx);
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.mouse_in = true;
        input.mouse = pixo_ui::pt(153., 66.);
        for i in 0..6 {
            match i {
                0 => input.text = "studio".into(),
                1 => {
                    page.pending_submit = true;
                    input.keys.push(pixo_ui::KeyPress {
                        vk: 51,
                        ctrl: true,
                        shift: false,
                        alt: false,
                        repeat: false,
                    });
                }
                2 => input.wheel = -1.,
                3 => input.keys.push(pixo_ui::KeyPress {
                    vk: 27,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                }),
                4 => input.down[0] = true,
                _ => {
                    input.down[0] = false;
                    input.released[0] = true;
                }
            }
            input.pressed[0] = i == 4;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, i as f64 * 0.1);
            page.draw(&mut ui, &mut cx, rect(0., 10., 440., 252.));
            off.end(&gfx, ui.end()).unwrap();
            assert_eq!(state.focus, id("search.query"));
            assert!(!page.pending_submit);
            assert_eq!(page.query, if i < 3 { "studio" } else { "" });
            assert!(
                page.scope
                    == match i {
                        0 => Scope::All,
                        1 => Scope::Files,
                        5 => Scope::Apps,
                        _ => Scope::Folders,
                    }
            );
            input.end_frame();
        }
        page.hidden();
        page.shown(&mut cx);
        assert_eq!(page.query, "regular");
        assert!(page.scope == Scope::All);
        assert!(!page.launcher);
    }
}
