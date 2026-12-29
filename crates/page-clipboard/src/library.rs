use super::*;
use pixo_kit::{capsule, Tone};

#[derive(Default)]
pub(super) struct Library {
    source: std::sync::Weak<ClipSnapshot>,
    query: String,
    found: Vec<bool>,
    group: String,
    filter: usize,
    pub editor: Option<Editor>,
}
#[derive(Default)]
pub(super) struct Editor {
    clip: Option<u64>,
    favorite: bool,
    collection: String,
}

impl Library {
    // Remember only which indices match. Avoid normalizing long snippets on
    // each animation frame, and never retain a second copy of clipboard text.
    pub fn search(&mut self, clips: &Arc<ClipSnapshot>, q: &str) {
        if q.is_empty() {
            self.query.clear();
            return;
        }
        if self.query == q && self.source.ptr_eq(&Arc::downgrade(clips)) {
            return;
        }
        self.source = Arc::downgrade(clips);
        self.query = q.to_string();
        self.found.clear();
        self.found.extend(clips.clips.iter().map(|c| {
            c.text
                .as_deref()
                .unwrap_or("Picture")
                .to_lowercase()
                .contains(q)
                || c.collection.to_lowercase().contains(q)
        }));
    }
    pub fn matches(&self, i: usize) -> bool {
        self.query.is_empty() || self.found.get(i) == Some(&true)
    }
    pub fn filtered(&self) -> bool {
        self.filter != 0
    }
    pub fn title(&self) -> String {
        match self.filter {
            1 => t("Favorites"),
            2 => t("Pinned"),
            3 => self.group.clone(),
            _ => t("Clipboard"),
        }
    }
    pub fn includes(&self, c: &Clip) -> bool {
        match self.filter {
            1 => c.favorite,
            2 => c.pinned,
            3 => c.collection == self.group,
            _ => true,
        }
    }
}
impl ClipboardPage {
    pub fn sample_library() -> Self {
        let mut demo = Self::sample();
        demo.library.editor = Some(Editor::default());
        demo
    }
    pub(super) fn open_library(&mut self, ui: &mut Ui, cx: &mut Cx, key: Option<u64>) {
        let item = self.clips.clips.iter().find(|c| Some(c.id) == key);
        self.library.editor = Some(Editor {
            clip: key,
            favorite: item.is_some_and(|c| c.favorite),
            collection: item.map(|c| c.collection.clone()).unwrap_or_default(),
        });
        self.confirm = None;
        self.keyboard(cx, false);
        ui.set_focus(0);
        ui.st.scroll(id("clips.groups")).jump(0.);
        *ui.edit_state(id("clips.group.name")) = Default::default();
        ui.animate();
    }
    pub(super) fn library_panel(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let mut e = self.library.editor.take().unwrap();
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let editing = e.clip.is_some();
        let mut close = capsule(
            ui,
            th,
            id("clips.back"),
            at(0., 3., 60., 26.),
            &t("Back"),
            Tone::Plain,
        )
        .clicked
            || ui.take_key(vk::ESCAPE, false, false);
        ui.cv.text(
            &t(if editing {
                "Save snippet"
            } else {
                "Collections"
            }),
            at(72., 3., 190., 26.),
            &th.title(14.).middle(),
        );
        if editing {
            if capsule(
                ui,
                th,
                id("clips.favorite"),
                at(r.w - 120., 3., 120., 26.),
                if e.favorite {
                    "★  Favorite"
                } else {
                    "☆  Favorite"
                },
                if e.favorite {
                    Tone::Selected
                } else {
                    Tone::Plain
                },
            )
            .clicked
            {
                e.favorite = !e.favorite;
            }
            let edit = field(
                ui,
                th,
                id("clips.group.name"),
                at(0., 38., r.w - 124., 29.),
                &mut e.collection,
                &t("New or existing collection"),
            );
            if edit.gained_focus {
                self.keyboard(cx, true);
            }
            e.collection = e
                .collection
                .chars()
                .filter(|c| !c.is_control())
                .take(24)
                .collect();
            if !close
                && (edit.submitted
                    || capsule(
                        ui,
                        th,
                        id("clips.save"),
                        at(r.w - 117., 38., 117., 29.),
                        &t("Save & pin"),
                        Tone::Accent,
                    )
                    .clicked)
            {
                let key = e.clip.unwrap();
                let saved = if let Some(l) = &self.live {
                    l.history.organize(key, e.favorite, &e.collection)
                } else if let Some(c) = Arc::make_mut(&mut self.clips)
                    .clips
                    .iter_mut()
                    .find(|c| c.id == key)
                {
                    c.favorite = e.favorite;
                    c.collection = e.collection.trim().into();
                    c.pinned = true;
                    true
                } else {
                    false
                };
                if !saved {
                    cx.cmds.push(Cmd::Notice {
                        glyph: "!".into(),
                        title: t("Clip no longer available"),
                        sub: String::new(),
                    });
                }
                close = true;
            }
        } else {
            if let Some(i) = tab_segment(
                ui,
                th,
                id("clips.library.filter"),
                at(0., 38., r.w, 29.),
                &[&t("All"), &t("Favorites"), &t("Pinned")],
                if self.library.filter == 3 {
                    0
                } else {
                    self.library.filter
                },
            ) {
                self.library.filter = i;
                close = true;
            }
        }
        let mut groups = std::collections::BTreeMap::new();
        for clip in &self.clips.clips {
            if !clip.collection.is_empty() {
                *groups.entry(clip.collection.as_str()).or_insert(0usize) += 1;
            }
        }
        let list = at(0., 77., r.w, r.h - 80.);
        if groups.is_empty() {
            ui.cv.text(
                &t(if editing {
                    "Enter a name above to start a collection."
                } else {
                    "Use the folder beside a clip to save it here."
                }),
                list,
                &th.text_dim(12.).center().middle(),
            );
        } else {
            let sid = id("clips.groups");
            let o = ui.scroll_begin(sid, list);
            for (i, (group, n)) in groups.iter().enumerate() {
                let row = rect(o.x, o.y + i as f32 * 31., r.w - 6., 29.);
                let hit = pixo_kit::row_button(ui, th, pixo_ui::mix(sid, i as u64 + 1), row);
                ui.cv.text(
                    "\u{E8B7}",
                    rect(row.x, row.y, 28., 29.),
                    &th.icon(13.).color(th.accent).middle().center(),
                );
                ui.cv.text(
                    group,
                    rect(row.x + 34., row.y, row.w - 79., 29.),
                    &th.text(12.).semibold().middle().trim(),
                );
                ui.cv
                    .text(&n.to_string(), row, &th.text_dim(11.).right().middle());
                if hit.clicked {
                    if editing {
                        e.collection = group.to_string();
                        *ui.edit_state(id("clips.group.name")) = Default::default();
                    } else {
                        self.library.filter = 3;
                        self.library.group = group.to_string();
                        close = true;
                    }
                }
            }
            ui.scroll_end(sid, list, groups.len() as f32 * 31., &th.dim.into());
        }
        if close {
            ui.set_focus(0);
            self.keyboard(cx, false);
            ui.st.scroll(id("clips.history")).jump(0.);
            ui.animate();
        } else {
            self.library.editor = Some(e);
        }
    }
}

#[test]
fn filter_tracks_changed_snapshots_and_collection_titles() {
    let mut page = ClipboardPage::sample();
    page.library.search(&page.clips, "studio");
    assert!(page.library.matches(0));
    assert!(!page.library.matches(1));
    Arc::make_mut(&mut page.clips).clips[1].collection = "Studio".into();
    page.library.search(&page.clips, "studio");
    assert!(page.library.matches(1));
    page.library.search(&page.clips, "");
    assert!(page.library.matches(2));
}

#[test]
fn filters_are_distinct() {
    let mut library = Library::default();
    let clip = Clip {
        pinned: true,
        collection: "Work".into(),
        ..Default::default()
    };
    library.filter = 1;
    assert!(!library.includes(&clip));
    library.filter = 2;
    assert!(library.includes(&clip));
    library.filter = 3;
    library.group = "Work".into();
    assert!(library.includes(&clip));
    library.group = "Other".into();
    assert!(!library.includes(&clip));
}
