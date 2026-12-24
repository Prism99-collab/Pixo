use super::*;
use pixo_kit::{circle_button, fill_shape, stroke_shape};
use pixo_ui::{stop, EditStyle, Paint, TextStyle};

/// One animation per answer, independent of the provider's token rate. The
/// finished text layout determines the line breaks even during the reveal.
#[derive(Default)]
pub(super) struct Stream {
    live: bool,
    height: f32,
    fade_from: f32,
    started: f64,
    settled: Option<(u64, usize)>,
}

impl Stream {
    fn reveal(&mut self, height: f32, now: f64, reduced: bool) -> f32 {
        if height != self.height {
            self.fade_from = self.height;
            self.started = now;
            self.height = height;
        }
        if reduced || self.fade_from >= height {
            return 1.;
        }
        let left = (1. - (now - self.started) as f32 / 0.135).clamp(0., 1.);
        1. - 0.55 * left * left
    }

    fn draw(&mut self, ui: &mut Ui, words: &str, area: Rect, style: &TextStyle) -> f32 {
        if words.is_empty() || words == "…" {
            return 0.;
        }
        // One DirectWrite layout serves measurement and both paint passes.
        let Some(layout) = ui.cv.g.layout(words, style, area.w, f32::INFINITY) else {
            return 0.;
        };
        let h = layout.size.h.ceil();
        let alpha = self.reveal(h, ui.st.time, ui.st.reduce_motion);
        let origin = area.pos();
        if ui.visible(rect(area.x, area.y, area.w, h)) {
            let split = self.fade_from;
            let tail = rect(area.x, area.y + split, area.w, h - split);
            if alpha < 1. && ui.visible(tail) {
                if split > 0. {
                    ui.push_clip(rect(area.x, area.y, area.w, split));
                    ui.cv.draw_layout(&layout, origin, style.color);
                    ui.pop();
                }
                ui.push_clip(tail);
                ui.cv.draw_layout(&layout, origin, style.color.fade(alpha));
                ui.pop();
                ui.animate();
            } else {
                ui.cv.draw_layout(&layout, origin, style.color);
            }
        }
        h + 2.
    }
}

#[derive(Default)]
pub(super) struct Layout {
    session: u64,
    width: f32,
    font: String,
    total: f32,
    indexed: usize,
    replies: usize,
    last_reply: Option<usize>,
    rows: Vec<Measured>,
}

#[derive(Default)]
struct Measured {
    message: usize,
    reply: usize,
    top: f32,
    height: f32,
    meta: Option<String>,
    sources: Vec<(String, String)>,
}

impl Layout {
    // Message numbers and renderer slots differ because hidden tool messages
    // and user prompts do not occupy Markdown slots.
    fn index(&mut self, messages: &[serde_json::Value]) {
        for (message, m) in messages.iter().enumerate().skip(self.indexed) {
            if assistant::visible_text(m).is_none() {
                continue;
            }
            self.rows.push(Measured { message, reply: self.replies, ..Default::default() });
            if m["role"] == "assistant" {
                self.last_reply = Some(self.rows.len() - 1);
                self.replies += 1;
            }
        }
        self.indexed = messages.len();
    }

    fn first_visible(&self, scroll: f32) -> usize {
        self.rows.partition_point(|row| row.top + row.height + 6. < scroll)
    }
}

impl ChatPanel {
    // Replacements can have the same ID, timestamp and length after a retry.
    // Preserve the measured prefix only for a genuine append.
    pub(super) fn replace_transcript(&mut self, chat: Option<ChatSession>) {
        let append = self.chat.as_ref().zip(chat.as_ref()).is_some_and(|(old, new)| {
            old.id == new.id && new.messages.starts_with(&old.messages)
        });
        if !append {
            self.layout = Layout::default();
            self.rich.truncate(0);
            self.trail_open.clear();
        }
        self.chat = chat;
    }

    pub(super) fn last_answer(&self) -> Option<&str> {
        self.chat
            .as_ref()?
            .messages
            .iter()
            .rev()
            .filter(|m| m["role"] == "assistant")
            .find_map(assistant::visible_text)
            .map(|text| trail::leading(text).1)
    }
    pub(super) fn new_chat(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.voice.stop();
        self.voice.dictated = false;
        self.local = None;
        self.dock.sheet = Sheet::None;
        self.attachment = Default::default();
        self.selection = Default::default();
        self.replace_transcript(None);
        self.stream = Stream::default();
        self.error.clear();
        self.appeared = None;
        self.prompt.clear();
        *ui.edit_state(id("chat.prompt")) = Default::default();
        ui.set_focus(id("chat.prompt"));
        cx.cmds
            .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        self.request_recent(cx.settings.ai_history);
    }
    pub(super) fn history(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        if !cx.settings.ai_history {
            ui.cv.text(
                &t("Chat history is off"),
                r,
                &th.text_dim(12.).middle().center(),
            );
            return;
        }
        if let Some((key, mut title)) = self.dock.rename.take() {
            ui.cv.text(&t("Rename chat"), rect(r.x,r.y,r.w,22.), &th.title(13.).middle());
            let (_, enter) = input(ui, cx, "chat.rename", rect(r.x,r.y+27.,r.w,29.), &mut title, "Chat title");
            let valid = !title.trim().is_empty() && title.trim().chars().count() <= 100;
            let y = r.y + 64.;
            ui.cv.text(&format!("{}/100",title.chars().count()),rect(r.x,y,r.w-169.,26.),&th.text_dim(11.).middle());
            if capsule(ui,th,id("chat.rename.cancel"),rect(r.right()-162.,y,76.,26.),&t("Cancel"),Tone::Plain).clicked {
                ui.set_focus(id("chat.history.find"));
                return;
            }
            let save = capsule(ui,th,id("chat.rename.save"),rect(r.right()-80.,y,80.,26.),&t("Save"),
                if valid {Tone::Accent} else {Tone::Plain}).clicked;
            if valid && (enter || save) {
                if chat_store::rename(&key, &title) {
                    if let Some(chat) = self.chat.as_mut().filter(|c| c.id == key) {
                        chat.title = title.trim().to_owned();
                    }
                    self.history_search.reset();
                    if let Some(c) = self.recent.iter_mut().find(|c| c.id == key) {
                        c.title = title.trim().to_owned();
                    }
                    ui.set_focus(id("chat.history.find"));
                    ui.animate();
                    return;
                }
                self.error = t("Could not save the new title. The original chat was kept.");
            }
            self.dock.rename = Some((key,title));
            return;
        }
        let select_key = if ui.take_key(38, false, false) {
            -1
        } else if ui.take_key(40, false, false) {
            1
        } else {
            0
        };
        let delete_key = self.dock.filter.is_empty()
            && !ui.input.keys.iter().any(|k| k.vk == 46 && k.repeat)
            && ui.take_key(46, false, false);
        let (changed, submitted) = input(
            ui,
            cx,
            "chat.history.find",
            rect(r.x, r.y, r.w, 29.),
            &mut self.dock.filter,
            "Search your chats",
        );
        let b = rect(r.x, r.y + 35., r.w, r.h - 35.);
        let k = id("chat.history");
        if changed {
            self.dock.selected = 0;
            self.dock.armed = None;
            ui.st.scroll(k).jump(0.);
        }
        let Some(hits) = self.history_search.results(ui, &self.dock.filter, self.wake.as_ref(), &self.recent) else {
            ui.cv.text(&t("Searching chats…"), b, &th.text_dim(12.).middle().center());
            return;
        };
        let total = hits.len();
        self.dock.selected = self.dock.selected.min(total.saturating_sub(1));
        if total > 0 && select_key != 0 {
            self.dock.selected =
                (self.dock.selected as isize + select_key).rem_euclid(total as isize) as usize;
            self.dock.armed = None;
            let y = self.dock.selected as f32 * 48.;
            let scroll = ui.st.scroll(k);
            scroll.go(scroll.target.min(y).max(y + 44. - b.h));
            ui.animate();
        }
        ui.scroll_begin(k, b);
        let mut count = 0;
        let mut remove = None;
        for (c, snippet) in hits {
            let row = rect(b.x, b.y + count as f32 * 48., b.w - 10., 44.);
            let selected = count == self.dock.selected;
            if selected {
                fill_shape(ui, th, row, 8., th.accent.a(0.12));
            }
            let box_ = rect(row.x + 1., row.y + 8., 28., 28.);
            fill_shape(ui, th, box_, 8., th.accent.a(0.14));
            ui.cv
                .text("\u{E8BD}", box_, &TextStyle::icon(14., th.accent));
            let armed = self
                .dock
                .armed
                .as_ref()
                .is_some_and(|(key, until)| c.id == *key && *until > ui.st.time);
            let pick = rect(row.x, row.y, row.w - if armed { 86. } else { 69. }, row.h);
            if row_button(ui, th, id(&format!("chat.open.{}", c.id)), pick).clicked
                || (submitted && selected && !armed)
            {
                if let Some(chat) = chat_store::load(&c.id) {
                    self.attachment = Default::default();
                    self.layout = Layout::default();
                    self.rich.truncate(0);
                    self.trail_open.clear();
                    self.stream = Stream::default();
                    self.chat = Some(chat);
                } else {
                    self.error = t("Could not read this chat");
                }
                self.dock.sheet = Sheet::None;
                self.local = None;
                self.jump_to_reply = true;
                ui.set_focus(id("chat.prompt"));
                ui.animate();
            }
            ui.cv.text(
                &c.title,
                rect(row.x + 38., row.y + 1., pick.w - 42., 23.),
                &th.text(12.5).semibold().middle().trim(),
            );
            let date = pixo_core::time::local_from_unix(c.updated);
            let subtitle = if snippet.is_empty() {
                format!("{:02}/{:02}   ·   {} {}", date.day, date.month, c.turns, t("messages"))
            } else {
                snippet.clone()
            };
            ui.cv.text(
                &subtitle,
                rect(row.x + 38., row.y + 23., pick.w - 42., 18.),
                &th.text_dim(10.5).middle().trim(),
            );
            if armed {
                if capsule(
                    ui,
                    th,
                    id("chat.delete.confirm"),
                    rect(row.right() - 78., row.y + 8., 76., 27.),
                    &t("Delete?"),
                    Tone::Accent,
                )
                .clicked
                    || (selected && submitted)
                {
                    remove = Some(c.id.clone());
                }
            } else {
                let pen = rect(row.right() - 63., row.y + 7., 28., 28.);
                let edit = circle_button(ui, th, id(&format!("chat.rename.{}", c.id)), pen, "\u{E70F}", 12.);
                ui.tip(&edit, pen, &t("Rename chat"));
                if edit.clicked {
                    self.dock.armed = None;
                    self.dock.rename = Some((c.id.clone(), c.title.clone()));
                    *ui.edit_state(id("chat.rename")) = Default::default();
                    ui.edit_state(id("chat.rename")).to_end(&c.title);
                    ui.set_focus(id("chat.rename"));
                    ui.animate();
                }
                let bin = rect(row.right() - 31., row.y + 7., 28., 28.);
                let del = circle_button(
                    ui,
                    th,
                    id(&format!("chat.delete.{}", c.id)),
                    bin,
                    "\u{E74D}",
                    12.,
                );
                ui.tip(&del, bin, &t("Delete this chat"));
                if del.clicked || (selected && delete_key) {
                    self.dock.selected = count;
                    self.dock.armed = Some((c.id.clone(), ui.st.time + 4.));
                    ui.wake_in(4.);
                    ui.animate();
                }
            }
            count += 1;
        }
        if count == 0 {
            ui.cv
                .text(&t("No chats found"), b, &th.text_dim(12.).middle().center());
        }
        ui.scroll_end(k, b, count as f32 * 48., &th.dim.into());
        if let Some(key) = remove {
            chat_store::delete(&key);
            self.recent.retain(|c| c.id != key);
            self.history_search.reset();
            if self.chat.as_ref().is_some_and(|c| c.id == key) {
                self.replace_transcript(None);
            }
            self.dock.armed = None;
            ui.animate();
        }
    }

    pub(super) fn prompt_row(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> Rect {
        let th = cx.th;
        let pending = self.pending.is_some();
        let k = id("chat.prompt");
        let w = r.w - if cx.settings.ai_voice { 116. } else { 84. };
        let font = th.text(13.).wrap();
        let h = if pending {
            39.
        } else {
            (ui.cv.measure(&self.prompt, &font, w).h + 19.)
                .clamp(39., (r.h - 146.).max(39.).min(118.))
        };
        let back = rect(r.x, r.y + 4., 29., 30.);
        let focus = ui.fade(id("chat.composer.focus"), ui.has_focus(k) && !pending, 0.13);
        let composer = rect(r.x + 31., r.y + 1., r.w - 31., h - 2.);
        fill_shape(ui, th, composer, 10., th.ink.a(0.052 + focus * 0.015));
        stroke_shape(
            ui,
            th,
            composer.inset(0.5),
            10.,
            th.ink.mix(th.accent, focus).a(0.12 + focus * 0.28),
            1.,
        );
        let btn = circle_button(ui, th, id("chat.back"), back, "\u{E72B}", 13.);
        ui.tip(&btn, back, &t("Back to search"));
        if btn.clicked && !self.back() {
            self.leave = true;
        }
        let b = rect(r.x + 42., r.y + 9., w, h - 18.);
        let mut submit = false;
        if self.voice.busy() {
            ui.cv.text(&t("Voice input"), b, &th.text_dim(12.).middle());
        } else if pending {
            ui.cv.text(&t("Thinking…"), b, &th.text_dim(13.).middle());
        } else {
            let hint = t("Ask anything");
            let mut style = EditStyle::new(font).multiline(true).placeholder(&hint);
            style.caret = th.accent;
            style.selection = th.accent.a(0.3);
            let before = self.prompt.len();
            let ed = ui.edit(k, b, &mut self.prompt, &style);
            if ed.gained_focus {
                cx.cmds
                    .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
            }
            if ed.changed {
                self.command_index = 0;
                if cx.settings.notch_face {
                    self.face.configure_chat(cx.settings);
                    self.face.typed(before, &self.prompt, ui.st.time);
                }
                if !self.reviewing_message() { self.local = None; }
                self.dock.sheet = Sheet::None;
                self.error.clear();
            }
            submit = ed.submitted;
        }
        if !pending {
            self.voice_button(ui, cx, rect(r.right() - 66., r.y + 4., 29., 30.));
        }
        let send = rect(r.right() - 34., r.y + 4., 30., 30.);
        let ready = ui.fade(
            id("chat.composer.ready"),
            pending || !self.prompt.trim().is_empty(),
            0.14,
        );
        fill_shape(ui, th, send, 7., th.accent.a(0.06 + 0.27 * ready));
        let go = circle_button(
            ui,
            th,
            id("chat.submit"),
            send,
            if pending { "\u{E71A}" } else { "\u{E724}" },
            15.,
        );
        ui.tip(&go, send, &t(if pending { "Stop" } else { "Send · Enter" }));
        if pending && go.clicked {
            self.back();
            ui.animate();
        } else if !pending && !self.voice.busy() && (go.clicked || submit) {
            self.dock.sheet = Sheet::None;
            if self.attachment.active() {
                if self.attachment.payload().is_some() && !self.prompt.trim().is_empty() {
                    if self.prompt.trim().starts_with('/') || matches!(assistant::request(&self.prompt), Request::Web(_) | Request::Spotify(_) | Request::Find(_, true))
                        || dispatch::private_request(&self.prompt) {
                        self.error = t("Ask a question about the attachment without a web search or slash command.");
                    } else if let Some(wake) = self.wake.clone() {
                        self.voice.stop();
                        self.local = None;
                        self.provider_turn(cx, wake, None, None);
                    }
                }
            } else {
                self.submit_prompt(ui, cx);
            }
        }
        rect(r.x, r.y + h + 5., r.w, r.h - h - 43.)
    }

    pub(super) fn transcript(&mut self, ui: &mut Ui, cx: &Cx, r: Rect) {
        let th = cx.th;
        let key = id("chat.transcript");
        ui.scroll_begin(key, r);
        // Read after consuming this frame's wheel, before the new content height.
        // A reply arriving during a scroll must not pull the reader to the end.
        let follow = ui.st.scroll(key).at_bottom();
        let scroll = ui.st.scroll(key).y;
        let rich = &mut self.rich;
        let mut picked = None;
        let pending = self.pending.is_some();
        let speaking = self.voice.speaking();
        let session = self.chat.as_ref().map_or(0, |c| id(&c.id));
        let messages = self.chat.as_ref().map_or(&[][..], |chat| chat.messages.as_slice());
        let layout = &mut self.layout;
        if layout.session != session || layout.width != r.w || layout.font != cx.settings.notch_font
            || layout.indexed > messages.len()
        {
            if layout.session != session {
                rich.truncate(0);
            } else if layout.font != cx.settings.notch_font {
                rich.reset_measurements();
            }
            *layout = Layout { session, width: r.w, font: cx.settings.notch_font.clone(), ..Default::default() };
        }
        let first = layout.first_visible(scroll);
        let measured_count = layout.rows.len();
        layout.index(messages);
        let latest = layout.last_reply.map(|i| layout.rows[i].message);
        let stream = &mut self.stream;
        let completed_stream = stream.live && !pending && self.jump_to_reply && stream.height > 0.;
        if pending && (!stream.live || self.jump_to_reply) {
            *stream = Stream { live: true, ..Default::default() };
        } else if stream.live && !pending {
            stream.settled = latest.map(|i| (session, i));
            stream.live = false;
        }
        let face = &mut self.face;
        if cx.settings.notch_face {
            let completed = self.jump_to_reply && self.prompt.is_empty() && latest.is_some();
            face.configure_chat(cx.settings);
            face.speech_level(if speaking { self.voice.mouth_level() } else { None });
            let looking = pending && self.partial.lines().rev().take(3).any(|line|
                line.strip_prefix(trail::RUNNING).is_some_and(|text|
                    ["Searching", "Researching", "Reading", "Finding"].iter()
                        .any(|verb| text.trim_start().starts_with(verb))));
            face.track_input(self.prompt.chars().take(40).count(), looking);
            let failed = completed && latest.and_then(|i| messages.get(i)).and_then(assistant::visible_text)
                .is_some_and(|text| trail::leading(text).0.iter().any(trail::Step::failed));
            if failed { face.outcome_error(ui.st.time); }
            face.conversation(pending, speaking, completed && !failed, ui.st.time);
        }
        let now = pixo_core::time::local_now();
        let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
        let mut face_ideas = false;
        let mut avatar = |ui: &mut Ui, dot: Rect, number: Option<usize>| {
            if cx.settings.notch_face
                && (if pending {
                    number.is_none()
                } else {
                    number == latest
                })
            {
                let hit = ui.interact(id("chat.reply.face"), dot);
                face.interact(ui, &hit);
                if !pending && cx.current {
                    if hit.hovered { ui.tip(&hit, dot, &t("Show ideas")); }
                    face_ideas |= hit.clicked;
                }
                if ui.visible(dot) {
                    let slot = rect(dot.cx() - 21., dot.cy() - 12., 42., 24.);
                    if !face.docking(ui, dot) {
                        crate::face::draw(ui, th, slot, false, 0., hat, face);
                    }
                }
            } else {
                fill_shape(ui, th, dot, 7., th.accent.a(0.14));
                ui.cv
                    .text("\u{E945}", dot, &TextStyle::icon(13., th.accent));
            }
        };
        let opened = &mut self.trail_open;
        let mut draw_row = |ui: &mut Ui, y: f32, user: bool, text: &str, number: Option<usize>, measured: &Measured| {
            let meta = measured.meta.as_deref();
            let sources = &measured.sources;
            // The offset changes only the paint transform. Never animate measured
            // heights or the scroll range while a response is streaming.
            let turn = number.unwrap_or(usize::MAX - usize::from(user));
            let key = pixo_ui::mix(id("chat.turn") ^ session, turn as u64);
            // A final Markdown response replaces its live counterpart in place.
            let arrived = number.is_some_and(|i| stream.settled == Some((session, i)));
            let enter = if !arrived && (number.is_none() || number == latest) {
                ui.tween_from(key, 0., 1., 0.19, 0., pixo_ui::Ease::OutCubic)
            } else {
                1.
            };
            ui.push_offset(0., 5. * (1. - enter));
            ui.push_alpha(0.32 + 0.68 * enter);
            let style = rich::body_style(th, r.w - 49.);
            let b = if user {
                let max = (r.w - 102.).clamp(60., 360.);
                let size = ui.cv.measure(text, &style, max);
                // Wrapped messages retain the measured width so a last word
                // never shifts to a clipped extra line at fractional DPI.
                let width = if size.h > 22. { max + 24. } else {
                    (size.w.ceil() + 26.).min(max + 24.).max(40.)
                };
                let b = rect(r.right() - width - 12., y, width, size.h.ceil() + 15.);
                if ui.visible(b) {
                    let radii = [14., 5., 14., 14.];
                    let tint = th.accent.mix(th.ink, 0.10);
                    ui.cv.fill_rrect4(b, radii, Paint::diagonal(&[
                        stop(0., tint.a(0.11)), stop(1., tint.a(0.20)),
                    ]));
                    ui.cv.text(text, b.inset_xy(12., 7.), &style);
                }
                b
            } else {
                let header = rect(r.x + 2., y, r.w - 16., 24.);
                if ui.visible(header) {
                    avatar(ui, rect(header.x, y + 1., 22., 22.), number);
                    ui.cv.text(
                        "Pixo",
                        rect(header.x + 30., y, 62., 24.),
                        &th.text(12.5).semibold().middle().color(th.ink.mix(th.accent, 0.18)),
                    );
                    if number.is_none() {
                        for i in 0..3 {
                            let k = if ui.st.reduce_motion {
                                0.5
                            } else {
                                0.5 + 0.5 * (ui.st.time as f32 * 6. - i as f32).sin()
                            };
                            ui.cv.fill_circle(
                                pixo_ui::pt(header.x + 69. + 7. * i as f32, y + 12. - k * 1.5),
                                1.8,
                                th.accent.a(0.3 + 0.7 * k),
                            );
                        }
                        if !ui.st.reduce_motion {
                            ui.wake_in(1. / 30.);
                        }
                    }
                }
                let mut area = rect(header.x + 30., y + 28., header.w - 33., 0.);
                let top = area.y;
                let plain = |ui: &mut Ui, text: &str, area: Rect| {
                    if text.is_empty() || text == "…" {
                        return 0.;
                    }
                    let h = ui.cv.measure(text, &style, area.w).h.ceil() + 2.;
                    let line = rect(area.x, area.y, area.w, h);
                    if ui.visible(line) {
                        ui.cv.text(text, line, &style);
                    }
                    h
                };
                let trail_key = pixo_ui::mix(id("chat.trail") ^ session, turn as u64);
                let mut height = if number.is_some() {
                    let (steps, body) = trail::leading(text);
                    if !steps.is_empty() {
                        let mut open = opened.contains(&trail_key);
                        area.y += trail::chip(ui, th, trail_key, &steps, &mut open, area);
                        if open {
                            opened.insert(trail_key);
                        } else {
                            opened.remove(&trail_key);
                        }
                    }
                    let index = measured.reply;
                    rich.draw(ui, th, index, body, area).unwrap_or_else(|| plain(ui, body, area))
                } else {
                    let (steps, words) = trail::live(text);
                    if !steps.is_empty() {
                        area.y += trail::draw(ui, th, trail_key, &steps, area) + 6.;
                    }
                    stream.draw(ui, &words, area, &style)
                };
                height += trail::source_chips(ui, th, pixo_ui::mix(trail_key, 7), sources, rect(area.x, area.y + height + 4., area.w, 0.));
                let footer = meta.map_or(0., |meta| {
                    let line = rect(area.x, area.y + height + 2., area.w, 16.);
                    if ui.visible(line) {
                        ui.cv.text(&meta, line, &th.text_dim(10.5).middle().trim());
                    }
                    18.
                });
                let h = area.y - top + height + 28. + footer;
                let guide = rect(header.x + 10.5, y + 30., 1., h - 37.);
                if h >= 70. && ui.visible(guide) {
                    ui.cv.fill_rect(guide, Paint::vertical(&[
                        stop(0., th.accent.a(0.26)), stop(1., th.accent.a(0.02)),
                    ]));
                }
                rect(header.x, y, header.w, h)
            };
            if let Some(index) = number.filter(|_| !pending) {
                if let Some(action) = actions::toolbar(ui, th, r, b, user, index, speaking) {
                    picked = Some((index, action));
                }
            }
            if ui.contains_mouse(b) {
                let resp = ui.interact(pixo_ui::mix(key, 1), b);
                if resp.right_clicked {
                    pixo_ui::win::set_clipboard_text(text);
                }
                if user {
                    ui.tip(&resp, b, &t("Right-click to copy"));
                }
            }
            ui.pop();
            ui.pop();
            b.h
        };
        // Binary search the previous frame's offsets, then visit only the
        // viewport. On a resize or append also measure the new tail once.
        let mut top = layout.rows.get(first).filter(|_| first < measured_count)
            .map_or(layout.total.max(6.), |row| row.top);
        let mut index = first;
        while index < layout.rows.len() {
            let row = &mut layout.rows[index];
            if index < measured_count && top > scroll + r.h + 6. && top == row.top {
                // The suffix did not shift. Jump straight to the new rows.
                index = measured_count;
                top = layout.total;
                continue;
            }
            let fresh = index >= measured_count;
            index += 1;
            let m = &messages[row.message];
            let user = m["role"] == "user";
            row.top = top;
            if fresh || top <= scroll + r.h + 6. {
                let text = assistant::visible_text(m).unwrap_or_default();
                if fresh || row.message >= 2048 {
                    row.meta = assistant::meta(m);
                    row.sources = serde_json::from_value(m["sources"].clone()).unwrap_or_default();
                }
                row.height = draw_row(ui, r.y + top, user, text, Some(row.message), row);
                if row.message >= 2048 {
                    row.meta = None;
                    row.sources = Vec::new();
                }
            }
            top += row.height + if user { 9. } else { 14. };
        }
        layout.total = top;
        let mut total = top;
        let mut last = layout.last_reply.map_or(0., |i| layout.rows[i].top);
        if let Some(job) = &self.pending {
            let scratch = Measured::default();
            if let Some(submitted) = job.submitted.as_deref() {
                total += draw_row(ui, r.y + total, true, submitted, None, &scratch) + 9.;
            }
            last = total;
            let text = if self.partial.is_empty() { "…" } else { &self.partial };
            total += draw_row(ui, r.y + total, false, text, None, &scratch) + 14.;
        }
        rich.truncate(layout.replies);
        ui.scroll_end(key, r, total, &th.dim.into());
        if face_ideas {
            self.toggle(Sheet::Ideas, cx);
            ui.animate();
        }
        if let Some((index, action)) = picked {
            self.message_action(ui, cx, index, action);
        }
        if let Some((text, until)) = self.action_note {
            if until > ui.st.time {
                let note = rect(r.x + 4., r.y + 1., r.w - 12., 23.);
                fill_shape(ui, th, note, 7., th.sheet);
                ui.cv
                    .text(&t(text), note, &th.text(11.).middle().center().trim());
                ui.wake_in(until - ui.st.time);
            } else {
                self.action_note = None;
            }
        }
        if std::mem::take(&mut self.jump_to_reply) {
            if completed_stream {
                // Do not fling the reader back to the top after the last token.
                ui.st.scroll(key).go(total);
            } else {
                ui.st.scroll(key).jump(last.min((total - r.h).max(0.)));
            }
            ui.animate();
        } else if pending && follow && !ui.st.scroll(key).at_bottom() {
            ui.st.scroll(key).go(total);
            ui.animate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_answer_reveals_each_line_once_without_restarting_on_tokens() {
        let mut stream = Stream::default();
        let first = stream.reveal(19., 0., false);
        let middle = stream.reveal(19., 0.06, false);
        assert!(first < middle && middle < 1.);
        assert_eq!(stream.reveal(19., 0.14, false), 1.);
        assert_eq!(stream.reveal(38., 0.15, false), first);
        assert_eq!(stream.fade_from, 19.);
        assert_eq!(stream.reveal(57., 0.16, true), 1.);
        assert_eq!(stream.reveal(19., 0.17, false), 1.);
    }

    #[test]
    fn transcript_index_skips_hidden_turns_and_keeps_original_action_numbers() {
        let messages = [
            json!({"role":"system","content":"rules"}),
            json!({"role":"user","content":"hello"}),
            json!({"role":"assistant","auto":true,"content":"internal"}),
            json!({"role":"assistant","content":"first"}),
            json!({"role":"user","content":"next"}),
            json!({"role":"assistant","content":"second"}),
        ];
        let mut layout = Layout::default();
        layout.index(&messages[..4]);
        assert_eq!(layout.last_reply, Some(1));
        layout.index(&messages);
        layout.index(&messages);
        assert_eq!(layout.rows.iter().map(|r| (r.message, r.reply)).collect::<Vec<_>>(),
            [(1, 0), (3, 0), (4, 1), (5, 1)]);
        assert_eq!(layout.last_reply, Some(3));
        for (i, row) in layout.rows.iter_mut().enumerate() {
            row.top = 6. + i as f32 * 50.;
            row.height = 36.;
        }
        assert_eq!(layout.first_visible(0.), 0);
        assert_eq!(layout.first_visible(98.), 1);
        assert_eq!(layout.first_visible(99.), 2);
        assert_eq!(layout.first_visible(200.), 4);
    }

    #[test]
    fn transcript_retry_invalidates_even_in_the_same_second() {
        let mut panel = ChatPanel::default();
        let mut chat = ChatSession::new();
        chat.messages.push(json!({"role":"user","content":"hi"}));
        panel.replace_transcript(Some(chat.clone()));
        panel.layout.index(&chat.messages);
        chat.messages.push(json!({"role":"assistant","content":"hello"}));
        panel.replace_transcript(Some(chat.clone()));
        assert_eq!(panel.layout.rows.len(), 1);
        panel.layout.index(&chat.messages);
        chat.messages[1]["content"] = json!("different answer");
        panel.replace_transcript(Some(chat));
        assert!(panel.layout.rows.is_empty());
    }
}
