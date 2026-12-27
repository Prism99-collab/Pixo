mod library;
mod organize;
mod reader;
mod rewrite;
use crate::search_page::input;
use pixo_core::{loc::t, time::now_unix, Wake};
use pixo_kit::{capsule, fill_shape, row_button, Cmd, Cx, Tone};
use pixo_tools::notes::{self, Note, Notes};
use pixo_ui::{id, rect, EditStyle, Paint, Rect, Ui};
use std::sync::Arc;
/// Shared by detached chat and Search. Load once, on a worker only.
#[derive(Clone, Default)]
pub(crate) struct SharedNotes(Arc<std::sync::OnceLock<Arc<Notes>>>);

impl SharedNotes {
    fn load(&self, wake: Wake) -> Arc<Notes> {
        self.0.get_or_init(|| Notes::load(wake)).clone()
    }

    pub(crate) fn save(&self, text: &str, wake: Wake, cancel: &std::sync::atomic::AtomicBool) -> Result<(), &'static str> {
        if text.trim().is_empty() { return Err("Empty note"); }
        let store = self.load(wake);
        if store.unreadable() { return Err("Could not read Notes"); }
        if cancel.load(std::sync::atomic::Ordering::Acquire) { return Err("Cancelled"); }
        store.quick_note(text, now_unix());
        if store.flush_confirmed() { Ok(()) } else { Err("Note in memory · Disk save failed") }
    }
}

#[test]
#[ignore = "requires an empty PIXO_DATA scratch directory"]
fn detached_chat_and_search_share_confirmed_notes() {
    use std::sync::atomic::AtomicBool;
    assert!(std::env::var_os("PIXO_DATA").is_some_and(|dir| !dir.is_empty()));
    let file = pixo_core::paths::data("notes.json");
    assert!(!file.exists());
    let search = SharedNotes::default();
    let detached = search.clone();
    let store = search.load(pixo_core::no_wake());
    let body = "Pixo detached assistant fixture";
    assert!(detached.save(body, pixo_core::no_wake(), &AtomicBool::new(true)).is_err());
    assert!(store.search(body).is_empty());
    detached.save(body, pixo_core::no_wake(), &AtomicBool::new(false)).unwrap();
    assert_eq!(store.search(body).len(), 1);
    assert_eq!(Notes::load(pixo_core::no_wake()).search(body).len(), 1);
}

#[derive(Default)]
pub struct NotePanel {
    pub(crate) shared: SharedNotes,
    store: Option<Arc<Notes>>,
    loading: Option<std::sync::mpsc::Receiver<Arc<Notes>>>,
    matches: (String, u64, Vec<notes::NoteHit>),
    note: Option<Note>,
    filter: String,
    library: library::Library,
    organizer: Option<organize::Organizer>,
    return_to_list: bool,
    reminder: Option<(String, u64, i64, Option<i64>)>,
    wake: Option<Wake>,
    rewrite: rewrite::Rewrite,
    confirm: Option<(String, f64)>,
    removed: Option<(Note, f64)>,
}
impl Drop for NotePanel {
    fn drop(&mut self) {
        if let Some(notes) = &self.store {
            notes.set_open(None);
            notes.flush();
        }
    }
}
impl NotePanel {
    pub fn back(&mut self, ui: &mut Ui) -> bool {
        if self.organizer.take().is_none() {
            return false;
        }
        if self.return_to_list {
            self.note = None;
            if let Some(n) = &self.store {
                n.set_open(None);
            }
            ui.set_focus(id("note.find"));
        } else {
            ui.set_focus(id("note.title"));
        }
        self.return_to_list = false;
        ui.animate();
        true
    }

    pub fn focus_field(&self) -> &'static str {
        if self.organizer.is_some() {
            "note.tags"
        } else if self.note.is_some() {
            "note.title"
        } else {
            "note.find"
        }
    }
    pub fn prepare(&mut self, w: Wake) {
        self.wake = Some(w.clone());
        if self.store.is_some() || self.loading.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.loading = Some(rx);
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new()
            .name("note-loader".into())
            .spawn(move || {
                let _ = tx.send(shared.load(w.clone()));
                w();
            });
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(store) => self.store = Some(store),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
            self.loading = None;
        }
    }
    pub fn enter(&mut self, w: Wake) {
        self.poll();
        self.prepare(w);
    }

    // Offscreen captures have no event loop to wait for the background loader.
    pub fn load_fixture(&mut self) {
        assert!(pixo_core::paths::is_test_copy());
        self.store = Some(Notes::load(pixo_core::no_wake()));
    }
    pub fn hits(&mut self, q: &str) -> &[notes::NoteHit] {
        self.poll();
        let Some(store) = &self.store else { return &[] };
        let revision = store.revision();
        if self.matches.0 != q || self.matches.1 != revision {
            self.matches = (q.to_owned(), revision, store.search(q));
        }
        &self.matches.2
    }
    pub fn quick(&mut self, text: &str) -> bool {
        self.poll();
        let Some(store) = self.store.as_ref().filter(|s| !s.unreadable()) else {
            return false;
        };
        store.quick_note(text, now_unix());
        true
    }
    pub fn open(&mut self, key: &str, ui: &mut Ui) -> bool {
        let Some(store) = self.store.as_ref() else {
            return false;
        };
        let Some(note) = store.get(key) else {
            return false;
        };
        store.set_open(Some(key));
        *ui.edit_state(id("note.title")) = Default::default();
        *ui.edit_state(id("note.body")) = Default::default();
        self.rewrite = Default::default();
        self.organizer = None;
        self.return_to_list = false;
        self.note = Some(note);
        self.confirm = None;
        true
    }
    pub fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.poll();
        let Some(n) = &self.store else {
            if self.loading.is_some() {
                ui.cv.text(&t("Loading notes…"), r, &cx.th.text_dim(12.).middle().center());
                ui.wake_in(0.5);
            } else {
                let button = rect(r.x + (r.w - 170.) * 0.5, r.y + (r.h - 30.) * 0.5, 170., 30.);
                if capsule(ui, cx.th, id("note.retry"), button, &t("Retry loading notes"), Tone::Plain).clicked {
                    if let Some(wake) = self.wake.clone() {
                        self.prepare(wake);
                    }
                }
            }
            return;
        };
        let th = cx.th;
        let x = r.x;
        let y = r.y;
        let bar = rect(x, y, 320., 30.);
        let button = rect(x + 326., y, 70., 30.);
        let body = rect(x, y + 36., 396., 130.);
        if let (Some(editor), Some(note)) = (&mut self.organizer, &mut self.note) {
            match editor.draw(ui, cx, r, n, note) {
                organize::Outcome::Stay => {}
                _ => {
                    self.library.reveal(&note.id, n, &self.filter, ui);
                    self.back(ui);
                }
            }
            return;
        }
        if cx.current && ui.take_key(78, true, false) && !n.unreadable() {
            self.library = Default::default();
            self.filter.clear();
            *ui.edit_state(id("note.find")) = Default::default();
            self.rewrite = Default::default();
            let key = n.new_note(now_unix());
            self.note = n.get(&key);
            *ui.edit_state(id("note.title")) = Default::default();
            *ui.edit_state(id("note.body")) = Default::default();
            ui.set_focus(id("note.title"));
            cx.cmds
                .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        }
        if let Some(note) = &mut self.note {
            if self.rewrite.review(ui, cx, r, n, note, self.wake.as_ref()) {
                return;
            }
            if ui.take_key(9, false, false) || ui.take_key(9, false, true) {
                let target = if ui.has_focus(id("note.title")) {
                    "note.body"
                } else {
                    "note.title"
                };
                ui.set_focus(id(target));
            }
            let now = ui.st.time;
            let armed = self
                .confirm
                .as_ref()
                .is_some_and(|(key, until)| *key == note.id && *until > now);
            let bar = rect(x, y, if armed { 132. } else { 178. }, 30.);
            let clicked = if armed {
                capsule(
                    ui,
                    th,
                    id("note.confirm"),
                    rect(x + 136., y, 76., 30.),
                    &t("Delete?"),
                    Tone::Accent,
                )
                .clicked
            } else {
                let b = rect(x + 182., y, 30., 30.);
                let resp = pixo_kit::circle_button(ui, th, id("note.delete"), b, "\u{E74D}", 13.);
                ui.tip(&resp, b, &t("Delete note"));
                resp.clicked
            };
            if clicked {
                if armed {
                    if let Some(removed) = n.delete(&note.id) {
                        self.rewrite = Default::default();
                        self.removed = Some((removed, now + 10.));
                        ui.st.control_cue = Some("Eat");
                        self.note = None;
                        self.confirm = None;
                        ui.set_focus(id("note.find"));
                        ui.animate();
                        return;
                    }
                } else {
                    self.confirm = Some((note.id.clone(), now + 4.));
                    ui.wake_in(4.);
                    ui.animate();
                }
            }
            let pin = rect(x + 216., y, 30., 30.);
            let tag = rect(x + 250., y, 70., 30.);
            let button_pin = pixo_kit::circle_button(
                ui,
                th,
                id("note.pin"),
                pin,
                if note.pinned { "\u{E77A}" } else { "\u{E718}" },
                13.,
            );
            ui.tip(
                &button_pin,
                pin,
                &format!("{}  Ctrl+P", t(if note.pinned { "Unpin" } else { "Pin" })),
            );
            if button_pin.clicked || (cx.current && ui.take_key(80, true, false)) {
                if let Some(value) = n.toggle_pin(&note.id) {
                    note.pinned = value;
                }
            }
            let label = match note.priority {
                1 => "Important",
                2 => "Urgent",
                _ if !note.tag.is_empty() => &note.tag,
                _ => "Tags",
            };
            let hit = capsule(ui, th, id("note.tag"), tag, &t(label), Tone::Plain);
            ui.tip(&hit, tag, &t("Tags & priority"));
            if hit.clicked {
                self.confirm = None;
                self.return_to_list = false;
                self.organizer = Some(organize::Organizer::new(note, n, ui));
                return;
            }
            let (changed, enter) = input(ui, cx, "note.title", bar, &mut note.title, "Title");
            if enter {
                ui.set_focus(id("note.body"));
            }
            let show_tools = !note.body.trim().is_empty() && cx.settings.ai_chat;
            let unix = now_unix();
            let revision = n.revision();
            if self.reminder.as_ref().is_none_or(|(id, rev, minute, _)| {
                *id != note.id || *rev != revision || *minute != unix / 60
            }) {
                let local = pixo_core::time::local_from_unix(unix);
                let at = notes::note_when(note, unix, &|s| {
                    pixo_search::intent::when(s, &local)
                        .map(|at| pixo_core::time::unix_from_local(&at))
                });
                self.reminder = Some((note.id.clone(), revision, unix / 60, at));
            }
            let reminder = self.reminder.as_ref().and_then(|v| v.3);
            let body = if show_tools || reminder.is_some() {
                rect(body.x, body.y, body.w, body.h - 31.)
            } else {
                body
            };
            fill_shape(ui, th, body, 10., th.tile_flat);
            let mut style = EditStyle::new(th.text(12.)).multiline(false);
            style.continue_line = Some(notes::continue_list);
            let ed = if !ui.has_focus(id("note.body"))
                && (notes::checks(&note.body).1 > 0 || notes::has_links(&note.body))
            {
                reader::draw(ui, cx, body.inset(6.), n, note);
                Default::default()
            } else {
                ui.edit(id("note.body"), body.inset(8.), &mut note.body, &style)
            };
            if changed || ed.changed {
                self.confirm = None;
                n.edit(&note.id, &note.title, &note.body, now_unix());
            }
            let mut strip = rect(body.x, body.bottom() + 5., body.w, 26.);
            if let Some(at) = reminder.filter(|_| !changed && !ed.changed) {
                let text = notes::reminder_text(note);
                let set = crate::reminders::store().contains(&text, at);
                let b = rect(
                    strip.x,
                    strip.y,
                    if show_tools { 32. } else { 174. },
                    strip.h,
                );
                let label = if show_tools {
                    if set {
                        "\u{E73E}".to_owned()
                    } else {
                        "\u{E7ED}".to_owned()
                    }
                } else {
                    format!(
                        "{} · {}",
                        t(if set { "Set" } else { "Remind me" }),
                        crate::reminders::display(at)
                    )
                };
                let hit = row_button(ui, th, id("note.reminder"), b);
                fill_shape(
                    ui,
                    th,
                    b,
                    6.,
                    th.accent.a(if set || hit.hovered { 0.22 } else { 0.10 }),
                );
                let style = if show_tools {
                    th.icon(13.)
                } else {
                    th.text(11.)
                };
                ui.cv.text(&label, b, &style.middle().center().trim());
                ui.tip(
                    &hit,
                    b,
                    &format!(
                        "{} · {}",
                        t(if set { "Cancel reminder" } else { "Remind me" }),
                        crate::reminders::display(at)
                    ),
                );
                if hit.clicked && cx.current {
                    let cmd = if set {
                        crate::reminders::store().remove(&text, at);
                        crate::reminders::confirmation("Cancelled", at)
                    } else {
                        crate::reminders::schedule(&text, at)
                    };
                    cx.cmds.push(cmd);
                    ui.animate();
                }
                strip.x += 36.;
                strip.w -= 36.;
            }
            if show_tools {
                self.rewrite.toolbar(ui, cx, strip, n, note);
            }
            if ed.gained_focus {
                cx.cmds.push(Cmd::WantKeyboard(true));
                cx.cmds.push(Cmd::HoldOpen(true));
            }
            if capsule(ui, th, id("note.done"), button, &t("Done"), Tone::Accent).clicked
                || ed.submitted
            {
                self.rewrite = Default::default();
                self.confirm = None;
                self.library.reveal(&note.id, n, &self.filter, ui);
                self.note = None;
                n.set_open(None);
                ui.set_focus(id("note.find"));
            }
            return;
        }
        if n.unreadable() {
            ui.cv.text(
                &t("Could not read notes"),
                r,
                &th.text(12.).center().middle(),
            );
            return;
        }
        self.confirm = None;
        if cx.current && ui.take_key(70, true, false) {
            ui.set_focus(id("note.find"));
            cx.cmds
                .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        }
        let mut bar = bar;
        if let Some((_, until)) = &self.removed {
            if *until > ui.st.time {
                ui.wake_in(*until - ui.st.time);
                bar.w = 240.;
                if capsule(
                    ui,
                    th,
                    id("note.undo"),
                    rect(x + 246., y, 74., 30.),
                    &t("Undo"),
                    Tone::Plain,
                )
                .clicked
                {
                    if let Some((restored, _)) = self.removed.take() {
                        n.restore(restored.clone());
                        ui.st.control_cue = Some("Undo");
                        self.note = Some(restored);
                        *ui.edit_state(id("note.title")) = Default::default();
                        *ui.edit_state(id("note.body")) = Default::default();
                        ui.set_focus(id("note.title"));
                        ui.animate();
                        return;
                    }
                }
            } else {
                self.removed = None;
            }
        }
        let filter_button = rect(bar.right() - 90., bar.y, 90., bar.h);
        bar.w -= 96.;
        let switched = self.library.filter(ui, cx, filter_button, n);
        let (changed, submit) = input(
            ui,
            cx,
            "note.find",
            bar,
            &mut self.filter,
            "Find notes or #tag",
        );
        if changed || switched {
            self.library.selected = 0;
            ui.st.scroll(id("note.list")).jump(0.);
        }
        if capsule(ui, th, id("note.new"), button, &t("New"), Tone::Accent).clicked {
            self.library = Default::default();
            self.filter.clear();
            *ui.edit_state(id("note.find")) = Default::default();
            let key = n.new_note(now_unix());
            self.note = n.get(&key);
            *ui.edit_state(id("note.title")) = Default::default();
            *ui.edit_state(id("note.body")) = Default::default();
            ui.set_focus(id("note.title"));
            cx.cmds
                .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
            return;
        }
        if let Some(k) = self.library.draw(ui, cx, body, n, &self.filter, submit) {
            let organize = std::mem::take(&mut self.library.organize);
            if self.open(&k, ui) {
                ui.set_focus(id("note.title"));
                if organize {
                    self.return_to_list = true;
                    self.organizer = Some(organize::Organizer::new(
                        self.note.as_ref().unwrap(),
                        self.store.as_ref().unwrap(),
                        ui,
                    ));
                }
                cx.cmds
                    .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
                ui.animate();
            }
        }
    }
}

#[test]
#[ignore = "requires an empty isolated PIXO_DATA folder"]
fn delete_requires_confirmation_and_undo_restores_text() {
    assert!(pixo_core::paths::is_test_copy());
    assert!(!pixo_core::paths::data("notes.json").exists());
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(396, 168, 1.).unwrap();
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut panel = NotePanel::default();
    panel.enter(pixo_core::no_wake());
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while panel.loading.is_some() && std::time::Instant::now() < limit {
        std::thread::sleep(std::time::Duration::from_millis(5));
        panel.poll();
    }
    let store = panel.store.as_ref().unwrap().clone();
    let key = store.new_note(now_unix());
    store.edit(&key, "Plan", "Remember this", now_unix());
    panel.note = store.get(&key);
    let mut s = pixo_core::settings::Settings::default();
    let mut cx = Cx {
        th: &pixo_kit::Theme::from_settings(&s, 16),
        settings: &mut s,
        cmds: &mut Vec::new(),
        menu: &mut Default::default(),
        current: true,
    };
    for (i, x) in [195., 195., 195., 160., 160., 160., 270., 270., 270.]
        .into_iter()
        .enumerate()
    {
        input.mouse = pixo_ui::pt(x, 15.);
        input.pressed[0] = i % 3 == 1;
        input.down[0] = input.pressed[0];
        input.released[0] = i % 3 == 2;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 / 20.);
        panel.draw(&mut ui, &mut cx, rect(0., 0., 396., 168.));
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
        if i == 2 {
            assert!(panel.confirm.is_some() && store.get(&key).is_some());
        }
        if i == 5 {
            assert!(store.get(&key).is_none());
        }
    }
    assert_eq!(store.get(&key).unwrap().body, "Remember this");
    assert_eq!(panel.note.as_ref().unwrap().id, key);
}

#[test]
#[ignore = "requires a new isolated PIXO_DATA folder"]
fn quick_note_to_reader_toggle_and_list_continuation() {
    assert!(pixo_core::paths::is_test_copy());
    assert!(!pixo_core::paths::data("notes.json").exists());
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(396, 168, 1.).unwrap();
    let mut panel = NotePanel::default();
    panel.enter(pixo_core::no_wake());
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while panel.loading.is_some() && std::time::Instant::now() < limit {
        std::thread::sleep(std::time::Duration::from_millis(5));
        panel.poll();
    }
    let body = notes::quick_note_text("note: [ ] a first task").unwrap();
    assert!(panel.quick(body));
    let key = panel.hits("first")[0].id.clone();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut s = pixo_core::settings::Settings::default();
    let mut cx = Cx {
        th: &pixo_kit::Theme::from_settings(&s, 16),
        settings: &mut s,
        cmds: &mut Vec::new(),
        menu: &mut Default::default(),
        current: true,
    };
    for i in 0..6 {
        input.mouse = pixo_ui::pt(16., 52.);
        input.pressed[0] = i == 1;
        input.down[0] = i == 1;
        input.released[0] = i == 2;
        if i == 4 {
            input.keys.push(pixo_ui::KeyPress {
                vk: 13,
                ctrl: false,
                shift: false,
                alt: false,
                repeat: false,
            });
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64);
        if i == 0 {
            assert!(panel.open(&key, &mut ui));
        }
        if i == 3 {
            let note = panel.note.as_ref().unwrap();
            assert_eq!(notes::checks(&note.body), (1, 1));
            ui.set_focus(id("note.body"));
            ui.edit_state(id("note.body")).to_end(&note.body);
        }
        panel.draw(&mut ui, &mut cx, rect(0., 0., 396., 168.));
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
    }
    let store = panel.store.as_ref().unwrap();
    store.flush();
    let copy = Notes::load(pixo_core::no_wake());
    assert_eq!(copy.get(&key).unwrap().body, "[x] a first task\n[ ] ");
}
