//! The shortcut uses the full notch. Scopes belong to this visit only.
use super::*;
use pixo_core::loc::tr;
use pixo_kit::Theme;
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

    fn label(self) -> &'static str {
        tr(match self {
            Self::All => "All",
            Self::Apps => "Apps",
            Self::Files => "Files",
            Self::Folders => "Folders",
        })
    }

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
        let tint = shelf::tint(th);
        let bar = r.offset(0., -2.);
        let open = rect(bar.right() - 40., bar.y + 5., 35., bar.h - 10.);
        let filter = rect(open.x - 82., bar.y + 5., 78., bar.h - 10.);
        let key = id("launcher.scope");
        let picked = cx.menu.picked(key).or_else(|| {
            pixo_kit::wheel_selection(ui, key, filter, Scope::ORDER.len(), self.scope as usize)
        });
        let hotkey = (cx.current && !cx.menu.is_open())
            .then(|| (0..4).find(|i| ui.take_key(49 + *i as u16, true, false)))
            .flatten();
        if let Some(next) = picked
            .or(hotkey)
            .map(|i| Scope::ORDER[i])
            .filter(|s| *s != self.scope)
        {
            self.scope = next;
            self.wide_preview = false;
            ui.tween_restart(id("launcher.selection"), 0.);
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

        // One search surface. Keep the text position fixed as the filter changes.
        let scoped = self.scope != Scope::All;
        let focus = ui.fade(id("launcher.focus"), ui.has_focus(field), 0.16);
        ui.cv.fill_rrect(
            bar,
            14.,
            Paint::horizontal(&[
                stop(0., tint.a(0.115)),
                stop(0.45, th.ink.a(0.055)),
                stop(1., th.ink.a(0.08)),
            ]),
        );
        ui.cv.stroke_rrect(
            bar.inset(0.5),
            14.,
            Paint::horizontal(&[
                stop(0., tint.a(0.18 + 0.32 * focus)),
                stop(0.65, th.ink.a(0.09)),
                stop(1., tint.a(0.20)),
            ]),
            1.,
        );
        pixo_kit::signal_marks(ui, th, bar.inset_xy(6., 0.), 0.42 + 0.5 * focus);
        let hit = row_button(ui, th, key, filter);
        let lit = ui.fade(
            id("launcher.filtered"),
            scoped || hit.hovered || cx.menu.is_open_for(key),
            0.13,
        );
        let ink = th.dim.mix(tint, lit);
        ui.cv
            .fill_rect(rect(filter.x, filter.cy() - 8., 1., 16.), th.ink.a(0.14));
        ui.cv.text(
            self.scope.label(),
            rect(filter.x + 4., filter.y, filter.w - 23., filter.h),
            &th.text(11.5).semibold().color(ink).center().middle().trim(),
        );
        ui.cv.text(
            "\u{E70D}",
            rect(filter.right() - 22., filter.y, 15., filter.h),
            &th.icon(9.).color(ink).center().middle(),
        );
        if hit.hovered && !cx.menu.is_open() {
            ui.tip(&hit, filter, &format!("{}  ·  Ctrl+1–4", tr("Filter")));
        }
        if hit.clicked {
            cx.menu.open(
                ui,
                key,
                filter,
                Scope::ORDER
                    .iter()
                    .enumerate()
                    .map(|(i, scope)| {
                        pixo_kit::MenuItem::new(&format!("{}     Ctrl+{}", scope.label(), i + 1))
                            .checked(self.scope == *scope)
                    })
                    .collect(),
            );
            self.pending_submit = false;
            ui.set_focus(field);
        }
        let submit = ui.interact(id("search.submit"), open);
        if submit.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        let hot = ui.feedback(submit.id, &submit, 0.68);
        ui.cv
            .fill_rrect(open.inset(hot), 10., tint.a(0.17 + hot * 0.16));
        ui.cv.text(
            "\u{E751}",
            open.offset(hot, 0.),
            &th.icon(15.).color(tint.mix(th.ink, 0.55)).center().middle(),
        );
        ui.tip(&submit, open, tr("Open"));

        let before = self.query.len();
        let clear = rect(filter.x - 29., bar.y + 7., 26., 30.);
        let right = if before > 0 { clear.x } else { filter.x - 5. };
        let edit = rect(bar.x + 43., bar.y, right - bar.x - 43., bar.h);
        let hint = if scoped {
            self.scope.label()
        } else {
            tr("Search apps and files")
        };
        let mut style = EditStyle::new(th.text(15.)).placeholder(hint);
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
        let area = rect(bar.x, bar.y, 43., bar.h);
        if cx.settings.notch_face {
            self.face.configure(cx.settings);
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
        (
            changed,
            !cx.menu.is_open() && (submit.clicked || result.submitted),
        )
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
        if !split {
            heading(
                ui,
                th,
                body,
                if rows[self.selected / 8 * 8..]
                    .iter()
                    .all(|r| matches!(r.2, Action::Recent))
                {
                    "Recent"
                } else {
                    "Quick access"
                },
            );
            body.y += 30.;
            body.h -= 30.;
        }
        self.compact_grid(ui, th, body, rows, pick, options);
        let foot = rect(body.x, body.bottom() + 7., body.w - 57., 22.);
        let mut x = foot.x + 3.;
        if undo {
            x = hint(ui, th, foot, x, "Ctrl Z", "Restore to Frequent");
        } else if split && self.desktop.active {
            x = hint(ui, th, foot, x, "Ctrl D", "Quick access");
        } else if cx.settings.ai_chat {
            x = hint(ui, th, foot, x, "Tab", "Ask AI");
        }
        x = hint(ui, th, foot, x, "↑ ↓", "Select");
        hint(ui, th, foot, x, "↵", "Open");
    }
}

pub(super) fn heading(ui: &mut Ui, th: &Theme, body: Rect, title: &str) {
    ui.cv.text(
        tr(title),
        rect(body.x + 5., body.y, 137., 25.),
        &th.text(13.).semibold().middle().trim(),
    );
}

fn hint(ui: &mut Ui, th: &Theme, foot: Rect, x: f32, key: &str, label: &str) -> f32 {
    let font = th.text(10.).semibold().center().middle();
    let w = (ui.cv.measure(key, &font, 100.).w.ceil() + 10.).max(20.);
    let chip = rect(x, foot.cy() - 8.5, w, 17.);
    let style = th.text_dim(10.5).middle().trim();
    let label = tr(label);
    let len = ui.cv.measure(label, &style, 200.).w.ceil().min(81.);
    if chip.right() + len + 5. > foot.right() {
        return x;
    }
    ui.cv.fill_rrect(chip, 5., th.ink.a(0.085));
    ui.cv.text(key, chip, &font);
    ui.cv.text(
        label,
        rect(chip.right() + 5., foot.y, len + 1., foot.h),
        &style,
    );
    chip.right() + len + 23.
}

// Only used while the shell icon is loading or unavailable.
pub(super) fn icon_color(th: &Theme, action: &Action, glyph: &str) -> pixo_ui::Color {
    if let Action::Open(entry) = action {
        if entry.kind == Kind::File {
            if let Some(ext) = std::path::Path::new(&entry.target)
                .extension()
                .and_then(|s| s.to_str())
            {
                return results::accent(th, &ext.to_ascii_lowercase());
            }
        }
    }
    th.c(pixo_ui::rgb(match glyph {
        "\u{E8B7}" => 0xffc966,
        "\u{E756}" | "\u{E77F}" => 0x65dfbb,
        "\u{E8D6}" | "\u{E787}" => 0xff879e,
        "\u{E713}" | "\u{E91B}" => 0xc2a0ff,
        "\u{E715}" | "\u{E8EF}" | "\u{E774}" => 0x75caff,
        _ => return shelf::tint(th),
    }))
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
    fn launcher_preview_and_trackpad_respect_selection_and_escape() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(440, 272, 1.).unwrap();
        let mut page = SearchPage::default();
        let th = Theme::for_key("g6", 16);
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
        input.mouse = pixo_ui::pt(105., 145.);
        for (i, (key, wheel, selected, wide)) in [
            (0, 0., 0, false),
            (80, 0., 0, true),
            (40, 0., 1, true),
            (0, -0.5, 1, true),
            (0, -0.5, 2, true),
            (0, 1., 1, true),
            (27, 0., 1, false),
            (80, 0., 1, true),
            (80, 0., 1, false),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 0 {
                input.text = "studio".into();
            }
            if key != 0 {
                input.keys.push(pixo_ui::KeyPress {
                    vk: key,
                    ctrl: key == 80,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            input.wheel = wheel;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, i as f64 * 0.10);
            page.draw(&mut ui, &mut cx, rect(0., 10., 440., 252.));
            off.end(&gfx, ui.end()).unwrap();
            assert_eq!(
                (page.selected, page.wide_preview),
                (selected, wide),
                "frame {i}"
            );
            assert_eq!(page.query, "studio");
            assert_eq!(state.focus, id("search.query"));
            input.end_frame();
        }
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
        input.mouse = pixo_ui::pt(329., 35.);
        for i in 0..10 {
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
                4 | 7 => input.down[0] = true,
                6 => input.mouse = pixo_ui::pt(330., 104.),
                9 => {}
                _ => {
                    input.down[0] = false;
                    input.released[0] = true;
                }
            }
            input.pressed[0] = matches!(i, 4 | 7);
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, i as f64 * 0.1);
            page.draw(&mut ui, &mut cx, rect(0., 10., 440., 252.));
            cx.menu.draw(&mut ui, &th, rect(0., 0., 440., 272.));
            assert_eq!(cx.menu.is_open(), matches!(i, 5..=7), "frame {i}");
            off.end(&gfx, ui.end()).unwrap();
            assert_eq!(state.focus, id("search.query"));
            assert!(!page.pending_submit);
            assert_eq!(page.query, if i < 3 { "studio" } else { "" });
            assert!(
                page.scope
                    == match i {
                        0 => Scope::All,
                        1 => Scope::Files,
                        9 => Scope::Apps,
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
