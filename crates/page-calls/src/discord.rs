//! Follow the visible Discord chat until a draft pins its destination.
use super::*;
use pixo_notify::reply::room::{self, Destination, Room};
use std::time::{Duration, Instant};
type Request = (Option<Destination>, std::sync::mpsc::Sender<Option<Room>>);

const MAX_AGE: Duration = Duration::from_secs(4);
const SEND_LIMIT: Duration = Duration::from_secs(8);

struct Scan {
    rx: Receiver<Option<Room>>,
    started: Instant,
    preview: Option<Destination>,
}

#[derive(Default)]
pub(super) struct Panel {
    room: Room,
    thumbnails: [Option<pixo_ui::Image>; CHAT_ROWS],
    reading: Option<String>,
    reduce_motion: bool,
    pinned: Option<Destination>,
    scan: Option<Scan>,
    worker: Option<std::sync::mpsc::SyncSender<Request>>,
    refresh: u64,
    last: Option<Instant>,
    tab: usize,
    offset: usize,
    lifetime: Arc<()>,
    send_started: Option<Instant>,
}

impl Panel {
    pub(super) fn timed_out(&self) -> bool {
        self.send_started.is_some_and(|t| t.elapsed() >= SEND_LIMIT)
    }
    pub(super) fn finish_job(&mut self) {
        self.send_started = None;
        self.lifetime = Arc::new(());
    }
    pub(super) fn release_graphics(&mut self) {
        self.thumbnails = Default::default();
    }
    fn clear_chat(&mut self) {
        self.reading = None;
        self.room.lines.clear();
        self.room.media.clear();
        self.release_graphics();
    }
    pub(super) fn pause(&mut self) {
        self.release_graphics();
        self.reading = None;
        self.room = Room::default();
        self.last = None;
        self.scan = None;
        self.worker = None;
        self.refresh = 0;
    }
    fn ready(&self) -> bool {
        self.last.is_some_and(|at| at.elapsed() < MAX_AGE) && self.selected().is_some()
    }
    fn selected(&self) -> Option<usize> {
        self.pinned
            .as_ref()
            .and_then(|p| self.room.targets.iter().position(|d| d.same(p)))
    }
    fn bind_target(&mut self, blank: bool) {
        // Never carry a typed reply into a different chat automatically.
        if !blank || self.selected().is_some() {
            return;
        }
        if self.room.targets.len() == 1 && !self.room.multiple_editors {
            self.pinned = self.room.targets.first().cloned();
            self.offset = 0;
        } else if !self.room.targets.is_empty() {
            self.pinned = None;
        }
    }
    fn poll(&mut self, wake: &Wake, blank: bool) {
        let now = time::tick_ms();
        if let Some(scan) = &self.scan {
            let result = match scan.rx.try_recv() {
                Ok(room) => room,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if self.last.is_some_and(|t| t.elapsed() >= MAX_AGE) {
                        self.release_graphics();
                        self.reading = None;
                        self.room = Room::default();
                    }
                    return;
                }
                Err(_) => None,
            };
            let scan = self.scan.take().unwrap();
            if scan.started.elapsed() >= MAX_AGE {
                self.release_graphics();
                self.reading = None;
                self.room = Room::default();
                self.refresh = now + 100;
                return;
            }
            if result.is_none() && self.last.is_some_and(|at| at.elapsed().as_millis() < 1400) {
                self.refresh = now + 180;
                return;
            }
            let incoming = result.unwrap_or_default();

            for (j, image) in self.thumbnails.iter_mut().enumerate() {
                let i = self.offset + j;
                // Avoid uploading a new texture on every frame of a still image.
                if self.room.lines.get(i) != incoming.lines.get(i)
                    || !same_thumbnail(
                        self.room.media.get(i),
                        incoming.media.get(i),
                        self.reduce_motion,
                    )
                {
                    *image = None;
                }
            }
            self.room = incoming;
            self.bind_target(blank);
            // Selection can change while an accessibility request is in flight.
            let preview_current = self.tab == 1
                && self.selected().is_some()
                && scan
                    .preview
                    .as_ref()
                    .zip(self.pinned.as_ref())
                    .is_some_and(|(a, b)| a.same(b));
            if !preview_current {
                self.clear_chat();
            }
            self.last = Some(scan.started);
            self.refresh = now
                + if self.tab == 1 && !preview_current && self.selected().is_some() {
                    0
                } else if preview_current && self.live_media() {
                    160u64
                        .saturating_sub(scan.started.elapsed().as_millis() as u64)
                        .max(80)
                } else if self.tab == 0 && !self.room.people.is_empty() {
                    // Aim for one sample every 180 ms, leaving the worker a
                    // break even if reading Discord's window took a long time.
                    180u64
                        .saturating_sub(scan.started.elapsed().as_millis() as u64)
                        .max(80)
                } else {
                    950
                };
        }
        if now >= self.refresh {
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = self.worker.get_or_insert_with(|| {
                let (requests, inbox) = std::sync::mpsc::sync_channel::<Request>(1);
                let wake = wake.clone();
                std::thread::spawn(move || {
                    while let Ok((preview, reply)) = inbox.recv() {
                        if reply.send(room::snapshot(preview.as_ref())).is_ok() {
                            wake();
                        }
                    }
                });
                requests
            });
            let preview = if self.tab == 1 {
                self.pinned.clone()
            } else {
                None
            };
            self.scan = Some(Scan {
                rx,
                started: Instant::now(),
                preview: preview.clone(),
            });
            if worker.try_send((preview, tx)).is_err() {
                self.worker = None;
            }
        }
    }
}

// Discord exposes a speaking flag, not a per-person audio level. Use a
// bounded activity animation and leave the three bars visible without motion.
fn voice_bars(phase: Option<f32>) -> [f32; 3] {
    let Some(t) = phase else { return [7., 14., 9.] };
    [0., 1., 2.].map(|j| 9. + 4. * (t * 13. + j * 2.).sin() + 1.5 * (t * 21. - j).cos())
}

fn chat_parts(line: &str) -> (&str, &str, &str, &str) {
    let mut parts = line.splitn(4, '\t');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(name), Some(time), Some(body)) => (name, time, body, parts.next().unwrap_or("")),
        _ => ("", "", line, ""),
    }
}

const CHAT_ROWS: usize = 4;
const PEOPLE_PER_PAGE: usize = 9;

fn page_start(index: usize, slots: usize, count: usize) -> usize {
    index.min(count.saturating_sub(1)) / slots * slots
}

fn active_summary(people: &[room::Person], offset: usize) -> Option<(String, usize)> {
    let mut speakers = people
        .iter()
        .enumerate()
        .filter(|(_, p)| p.speaking && !p.muted)
        .peekable();
    speakers.peek()?;
    let mut names = String::new();
    let mut other = None;
    let mut total = 0;
    for (i, p) in speakers {
        if !(offset..offset + PEOPLE_PER_PAGE).contains(&i)
            && (other.is_none()
                || (i >= offset + PEOPLE_PER_PAGE && other.is_some_and(|prev| prev < offset)))
        {
            other = Some(i)
        }
        if total < 2 {
            if total > 0 {
                names.push_str(", ")
            }
            names.extend(p.name.chars().take(16));
        }
        total += 1;
    }
    if total > 2 {
        names.push_str(&format!(" +{}", total - 2))
    }
    Some((
        names,
        other.map_or(offset, |i| page_start(i, PEOPLE_PER_PAGE, people.len())),
    ))
}

fn same_thumbnail(
    old: Option<&Option<room::Thumbnail>>,
    new: Option<&Option<room::Thumbnail>>,
    freeze: bool,
) -> bool {
    match (old, new) {
        (Some(Some(a)), Some(Some(b))) => {
            a.width == b.width && a.height == b.height && (freeze || a.bgra == b.bgra)
        }
        _ => false,
    }
}

impl Panel {
    fn live_media(&self) -> bool {
        !self.reduce_motion
            && self
                .room
                .media
                .iter()
                .skip(self.offset)
                .take(CHAT_ROWS)
                .any(Option::is_some)
    }

    pub(super) fn close_reader(&mut self) -> bool {
        self.reading.take().is_some()
    }

    fn thumbnail<'a>(&'a mut self, ui: &Ui, slot: usize) -> Option<&'a pixo_ui::Image> {
        let frame = self
            .room
            .media
            .get(self.offset + slot)
            .and_then(Option::as_ref);
        self.thumbnails.get_mut(slot).and_then(|cache| {
            if cache.is_none() {
                let frame = frame?;
                if frame.width > 1024 || frame.height > 1024 {
                    return None;
                }
                *cache = ui
                    .cv
                    .g
                    .image_from_bgra(frame.width, frame.height, &frame.bgra);
            }
            cache.as_ref()
        })
    }

    fn reader(&mut self, ui: &mut Ui, th: &pixo_kit::Theme, area: Rect) {
        let Some(line) = &self.reading else { return };
        let media_slot = self
            .room
            .lines
            .iter()
            .position(|l| l == line)
            .and_then(|i| i.checked_sub(self.offset))
            .filter(|i| *i < CHAT_ROWS);
        if let Some(slot) = media_slot {
            self.thumbnail(ui, slot);
        }
        let Some(line) = &self.reading else { return };
        let (name, time, body, kind) = chat_parts(line);
        let mut text = area;
        let mut header = text.cut_top(24.);
        let back = header.cut_right(80.);
        ui.cv.text(
            time,
            header.cut_right(68.),
            &th.text_dim(11.).middle().right(),
        );
        ui.cv.text(
            if name.is_empty() { "Message" } else { name },
            header,
            &th.title(12.).middle().trim(),
        );
        if button(
            ui,
            th,
            id("dc.close_reader"),
            back,
            "\u{E72B}",
            "Chat",
            false,
        )
        .clicked
        {
            self.close_reader();
            ui.wake_in(0.);
            return;
        }
        if !kind.is_empty() {
            if let Some(i) = media_slot {
                if let Some(Some(img)) = self.thumbnails.get(i) {
                    ui.cv.image(
                        img,
                        text.cut_left(100.).inset_xy(4., 2.),
                        4.,
                        1.,
                        pixo_ui::Fit::Contain,
                    );
                }
            }
        }
        let key = id("dc.read.scroll");
        let style = th.text(13.).wrap();
        let width = text.w - 10.;
        // Fit whole baselines above the composer, including when the user changes fonts.
        let line_h = ui.cv.measure("Ag", &style, width).h.max(1.);
        text.h = ((text.h / line_h).floor().max(1.) * line_h)
            .ceil()
            .min(text.h);
        let height = ui.cv.measure(body, &style, width).h.ceil();
        let origin = ui.scroll_begin(key, text);
        ui.cv
            .text(body, rect(origin.x + 2., origin.y, width, height), &style);
        ui.scroll_end(key, text, height, &th.dim.a(0.55).into());
    }

    fn draw_chat(
        &mut self,
        ui: &mut Ui,
        th: &pixo_kit::Theme,
        area: Rect,
        slots: usize,
    ) -> Option<String> {
        let mut detail = None;
        let visible = (self.room.lines.len() - self.offset).min(slots);
        let row_h = area.h / visible as f32;
        let row_at = |i: usize| rect(area.x, area.y + i as f32 * row_h, 398., row_h);
        // Room lines arrive newest first. Read top to bottom, with the latest at the bottom.
        let indices = (0..visible).rev().enumerate();
        let held = indices.clone().find_map(|(i, j)| {
            let hit = pixo_kit::row_button(ui, th, mix(id("dc.line"), i as u64), row_at(i));
            if hit.hovered {
                detail = Some(
                    if chat_parts(&self.room.lines[self.offset + j]).3.is_empty() {
                        "Click to read · Hold for a quick look"
                    } else {
                        "Click to expand · Hold to preview"
                    }
                    .to_owned(),
                );
            }
            if hit.clicked {
                self.reading = Some(self.room.lines[self.offset + j].clone());
                ui.st.scroll(id("dc.read.scroll")).jump(0.);
                ui.wake_in(0.);
            }
            hit.held.then_some(j)
        });
        for (i, j) in indices {
            if held.is_some_and(|h| h != j) {
                continue;
            }
            let index = self.offset + j;
            self.thumbnail(ui, j);
            let (name, time, body, kind) = chat_parts(&self.room.lines[index]);
            let mut row = if held.is_some() || visible == 1 {
                area.with_w(398.)
            } else {
                row_at(i)
            };
            let expanded = row.h > 40.;
            let attachment = matches!(kind, "image" | "gif" | "file");
            if attachment {
                ui.cv.fill_rrect(row.inset_xy(0., 1.), 5., th.ink.a(0.055));
            }
            let color = th.accent.mix(th.ink, 0.55);
            if !expanded && !name.is_empty() {
                ui.cv.text(
                    name,
                    row.cut_left(80.).inset_xy(4., 0.),
                    &th.text(11.5).semibold().color(color).middle().trim(),
                );
            }
            if attachment {
                let block = row
                    .cut_left(if expanded { 85. } else { 44. })
                    .inset_xy(3., 2.);
                let image = self.thumbnails.get(j).and_then(Option::as_ref);
                if let Some(img) = image {
                    ui.cv.image(img, block, 3., 1., pixo_ui::Fit::Contain);
                } else {
                    let glyph = match kind {
                        "file" => "\u{E8A5}",
                        "gif" => "\u{E768}",
                        _ => "\u{EB9F}",
                    };
                    ui.cv.text(
                        glyph,
                        block,
                        &th.icon(if expanded { 22. } else { 14. })
                            .middle()
                            .center()
                            .color(th.accent.mix(th.ink, 0.42)),
                    );
                }
            }
            let mut header = if expanded { row.cut_top(18.) } else { row };
            if !time.is_empty() {
                ui.cv.text(
                    time,
                    header.cut_right(62.).inset_xy(4., 0.),
                    &th.text_dim(10.5).right().middle().trim(),
                );
            }
            if expanded && !name.is_empty() {
                let author = header.cut_left(if attachment { header.w - 48. } else { header.w });
                ui.cv.text(
                    name,
                    author.inset_xy(4., 0.),
                    &th.text(11.5).semibold().color(color).middle().trim(),
                );
            }
            if attachment {
                let label = match kind {
                    "file" => "File",
                    "gif" => "GIF",
                    _ => "Media",
                };
                ui.cv.text(
                    label,
                    header.cut_left(43.),
                    &th.text_dim(10.5).semibold().middle().center(),
                );
            }
            let text = if expanded {
                row.inset_xy(4., 0.)
            } else {
                header.inset_xy(4., 0.)
            };
            let style = if expanded {
                th.text(12.)
                    .wrap()
                    .max_lines(if row.h >= 56. { 4 } else { 2 })
            } else {
                th.text(12.).middle()
            };
            let caption = if attachment && matches!(body, "GIF" | "Media" | "Attachment") {
                if expanded {
                    "Use Open to view in Discord"
                } else {
                    "Click to expand"
                }
            } else {
                body
            };
            ui.cv.text(caption, text, &style.trim());
        }
        detail
    }
}

impl CallsPage {
    pub(super) fn open_discord(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.stop();
        self.sheet = Sheet::Discord;
        self.discord.pause();
        self.until = 0;
        ui.set_focus(id("calls.message"));
        cx.cmds.push(Cmd::WantKeyboard(true));
    }

    fn send_discord(&mut self, target: Destination, text: String) {
        let Some(svc) = self.svc.clone() else {
            self.note("Discord unavailable");
            return;
        };
        let active_call = self.active.clone();
        // A call reset drops the panel even if a blocked worker is still alive.
        let lifetime = Arc::downgrade(&self.discord.lifetime);
        let requested = Instant::now();
        self.discord.send_started = Some(requested);
        target.request_foreground();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.chat.pending_draft = Some(self.message.clone());
        std::thread::spawn(move || {
            let active = || {
                lifetime.strong_count() > 0
                    && requested.elapsed() < SEND_LIMIT
                    && active_call.as_ref().is_none_or(|(key, _, start)| {
                        svc.notify.as_ref().is_some_and(|n| {
                            n.calls(|c, _| {
                                // Losing mic capture is not a channel change. A
                                // different call still invalidates an in-flight send.
                                c.call().is_none_or(|call| {
                                    call.key == *key && call.started_ms == *start
                                })
                            })
                        })
                    })
            };
            let result = target.submit(&text, &active);
            let _ = tx.send(result);
            (svc.wake)();
        });
    }

    pub(super) fn discord_body(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) {
        let th = cx.th;
        let busy = self.job.is_some();
        if let Some(svc) = self.svc.as_ref().filter(|_| cx.current && !busy) {
            self.discord.reduce_motion = ui.st.reduce_motion;
            self.discord.poll(&svc.wake, self.message.is_empty());
            // An unrelated repaint must not push the next sample further out.
            let wait_ms = if self.discord.scan.is_some() {
                950 // Worker wakes us on completion. Keep a staleness watchdog.
            } else {
                self.discord.refresh.saturating_sub(time::tick_ms())
            };
            ui.wake_in(wait_ms as f64 / 1000.);
        }
        if button(
            ui,
            th,
            id("dc.sync"),
            rect(x + 234., y - 35., 87., 26.),
            "\u{E72C}",
            &t("Sync"),
            false,
        )
        .clicked
            && !busy
        {
            self.discord.pause();
            self.discord.offset = 0;
            self.until = 0;
            ui.set_focus(id("calls.message"));
            cx.cmds.push(Cmd::WantKeyboard(true));
            return;
        }
        if button(
            ui,
            th,
            id("dc.open"),
            rect(x + 142., y - 35., 88., 26.),
            "\u{E8A7}",
            &t("Open"),
            false,
        )
        .clicked
            && !busy
        {
            if let Some(svc) = &self.svc {
                let wake = svc.wake.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                self.job = Some(rx);
                std::thread::spawn(move || {
                    let result = room::open();
                    let _ = tx.send(result);
                    wake();
                });
            }
            return;
        }

        let ready = self.discord.ready();
        let panel = &mut self.discord;
        let selected = panel.selected();
        let many =
            !panel.room.targets.is_empty() && (panel.room.multiple_editors || selected.is_none());
        if many {
            let label = selected
                .map(|i| format!("{}/{}", i + 1, panel.room.targets.len()))
                .unwrap_or_else(|| "Choose".into());
            if button(
                ui,
                th,
                id("dc.choose"),
                rect(x + 310., y - 6., 94., 22.),
                "\u{E76C}",
                &label,
                true,
            )
            .clicked
                && !busy
            {
                let index = selected.map_or(0, |i| (i + 1) % panel.room.targets.len());
                panel.pinned = panel.room.targets.get(index).cloned();
                panel.clear_chat();
                panel.offset = 0;
                panel.refresh = 0;
                self.until = 0;
                ui.set_focus(id("calls.message"));
                cx.cmds.push(Cmd::WantKeyboard(true));
                return;
            }
        }
        let dest = panel.pinned.as_ref();
        let title = dest.map(|d| d.name.as_str()).unwrap_or(if many {
            "Choose a conversation"
        } else if panel.last.is_some() {
            "Open a chat in Discord, then Sync"
        } else {
            "Checking Discord…"
        });
        let heading = rect(x, y - 6., 404., 22.);
        let dot = if ready {
            th.c(pixo_kit::sys::GREEN)
        } else {
            th.dim
        };
        ui.cv.fill_circle(pixo_ui::pt(x + 6., y + 5.), 3.5, dot);
        ui.cv.text(
            title,
            heading.margin(17., 0., 92., 0.),
            &th.title(13.).middle().trim(),
        );
        let hit = ui.interact(id("dc.name"), heading.margin(0., 0., 96., 0.));
        ui.tip(&hit, heading, title);
        if !many {
            ui.cv.text(
                if !ready {
                    if panel.last.is_none() {
                        "Connecting…"
                    } else {
                        "No editor"
                    }
                } else if dest.is_some_and(|d| d.server) {
                    "Server chat"
                } else {
                    "DM / Group"
                },
                rect(x + 314., y - 6., 90., 22.),
                &th.text_dim(11.).right().middle(),
            );
        }
        let mut speaker_jump = false;
        let mut detail = None;
        let mut footer_width = 404.;
        if panel.reading.is_some() && panel.tab == 1 && !panel.room.lines.is_empty() {
            panel.reader(ui, th, rect(x, y + 18., 404., 101.));
            detail = Some("Scroll to read · Esc returns to chat".into());
        } else {
            let people = if panel.room.people.is_empty() {
                "People".to_owned()
            } else {
                format!("People  {}", panel.room.people.len())
            };
            if let Some(i) = pixo_kit::tab_segment(
                ui,
                th,
                id("dc.tabs"),
                rect(x, y + 17., 404., 22.),
                &[&people, "Chat", "Quick replies"],
                panel.tab,
            ) {
                if i != 1 {
                    panel.clear_chat();
                } else {
                    panel.release_graphics();
                }
                panel.tab = i;
                panel.offset = 0;
                panel.refresh = 0;
                ui.wake_in(0.);
            }
            let area = rect(x, y + 41., 404., 78.);
            let (count, slots) = match panel.tab {
                0 => (panel.room.people.len(), PEOPLE_PER_PAGE),
                1 => (panel.room.lines.len(), CHAT_ROWS),
                _ => (cx.settings.call_replies.len(), 4),
            };
            let mut wheel = ui.wheel_over(area);
            if count > slots {
                footer_width = 296.;
                let page = page_start(panel.offset, slots, count) / slots;
                let pages = count.div_ceil(slots);
                let pager = rect(x + 300., y + 149., 104., 20.);
                let label = if panel.tab == 1 {
                    pages - page
                } else {
                    page + 1
                };
                ui.cv.text(
                    &format!("{label} / {pages}"),
                    pager,
                    &th.text_dim(10.5).middle().center(),
                );
                for (i, glyph) in ["\u{E76B}", "\u{E76C}"].iter().enumerate() {
                    let enabled = if i == 0 { label > 1 } else { label < pages };
                    let hit = rect(pager.x + 78. * i as f32, pager.y, 26., 20.);
                    let clicked =
                        pixo_kit::row_button(ui, th, mix(id("dc.page"), i as u64), hit).clicked;
                    icon(ui, th, hit, glyph, 11., enabled);
                    if clicked && enabled {
                        wheel = if i == 0 { 1. } else { -1. };
                        ui.wake_in(0.);
                    }
                }
            }
            let previous_offset = panel.offset;
            panel.offset = page_start(panel.offset, slots, count);
            panel.offset = if wheel != 0. {
                scroll_page(
                    panel.offset,
                    slots,
                    count,
                    if panel.tab == 1 { -wheel } else { wheel },
                )
            } else {
                panel.offset.min(count.saturating_sub(1) / slots * slots)
            };
            if panel.offset != previous_offset {
                panel.release_graphics();
                if panel.tab == 1 && panel.live_media() {
                    panel.refresh = 0;
                    ui.wake_in(0.);
                }
            }
            if count > slots {
                let n = count.div_ceil(slots) as f32;
                let h = area.h / n;
                let page = (panel.offset / slots) as f32;
                let position = if panel.tab == 1 { n - 1. - page } else { page };
                ui.cv
                    .fill_rrect(rect(x + 402., area.y + h * position, 2., h), 1., th.dim);
            }
            if count == 0 {
                let info = match panel.tab {
                    0 if panel.last.is_none() => "Looking for the call…",
                    0 if ready => "Show the voice room in Discord to see who's here.",
                    0 => "Open Discord and select the call or chat.",
                    1 => "No messages visible in this chat.",
                    _ => "Add quick replies in Calls preferences.",
                };
                ui.cv
                    .text(info, area, &th.text_dim(11.5).middle().center().trim());
            } else if panel.tab == 0 {
                let spacious = count <= 3;
                let row_height = area.h / count.min(PEOPLE_PER_PAGE).div_ceil(3) as f32;
                if let Some((names, jump)) = active_summary(&panel.room.people, panel.offset) {
                    let target = rect(x, y + 149., footer_width, 20.);
                    speaker_jump = jump != panel.offset
                        && !busy
                        && self.until <= time::tick_ms()
                        && (!many || ready);
                    if speaker_jump
                        && pixo_kit::row_button(ui, th, id("dc.speaker.jump"), target).clicked
                    {
                        panel.offset = jump;
                        ui.wake_in(0.);
                    }
                    detail = Some(if jump == panel.offset {
                        format!("Speaking   {names}")
                    } else {
                        format!("Show speakers  ›   {names}")
                    });
                } else if count > PEOPLE_PER_PAGE {
                    detail = Some("Scroll or use the arrows to see everyone".into())
                }
                let width = if spacious { 404. / count as f32 } else { 133. };
                for (i, p) in panel
                    .room
                    .people
                    .iter()
                    .skip(panel.offset)
                    .take(PEOPLE_PER_PAGE)
                    .enumerate()
                {
                    let r = rect(
                        x + width * (i % 3) as f32,
                        area.y + row_height * (i / 3) as f32,
                        width - 3.,
                        row_height - 1.,
                    );
                    let key = id(&p.name);
                    let active = p.speaking && !p.muted;
                    let motion = active && cx.current && !ui.st.reduce_motion;
                    let phase = motion.then(|| {
                        ui.wake_in(1. / 45.);
                        (ui.st.time % std::f64::consts::TAU) as f32 + (key % 31) as f32
                    });
                    let green = th.c(pixo_kit::sys::GREEN).mix(th.ink, 0.12);
                    let color = if active {
                        green
                    } else {
                        th.c(pixo_ui::rgb(
                            [0x9F9AFE, 0xED93BC, 0x64D6DB][(key % 3) as usize],
                        ))
                        .mix(th.ink, 0.18)
                    };
                    let radius = if spacious { 14. } else { 8.5 };
                    let circle = rect(
                        r.x + if spacious { 6. } else { 4. },
                        r.cy() - radius,
                        2. * radius,
                        2. * radius,
                    );
                    if active {
                        let pulse = phase.map_or(0., |t| (t * 8.).sin());
                        ui.cv.fill_rrect(r, 7., green.a(0.085));
                        ui.cv.stroke_circle(
                            circle.center(),
                            radius + 2.,
                            green.a(0.86 + 0.12 * pulse),
                            &pixo_ui::Stroke::new(1.6 + 0.35 * pulse),
                        );
                    }
                    ui.cv.fill_circle(
                        circle.center(),
                        radius,
                        color.a(if active { 0.25 } else { 0.15 }),
                    );
                    if spacious {
                        let status = if p.muted {
                            "Muted"
                        } else if active {
                            "Speaking"
                        } else if p.streaming {
                            "Sharing"
                        } else {
                            "In call"
                        };
                        ui.cv.text(
                            status,
                            r.margin(42., 22., 20., 0.),
                            &th.text(10.5)
                                .color(if p.streaming || active { color } else { th.dim })
                                .middle()
                                .trim(),
                        );
                    }
                    ui.cv.text(
                        &p.name.chars().take(1).collect::<String>(),
                        circle,
                        &th.title(if spacious { 14. } else { 10.5 })
                            .color(color)
                            .middle()
                            .center(),
                    );
                    ui.cv.text(
                        &p.name,
                        if spacious {
                            r.margin(42., 0., 5., 17.)
                        } else {
                            r.margin(26., 0., 19., 0.)
                        },
                        &th.text(if spacious { 12.5 } else { 11.5 })
                            .semibold()
                            .middle()
                            .trim(),
                    );
                    if active {
                        let center = r.cy() + if spacious { 11. } else { 0. };
                        for (j, h) in voice_bars(phase).into_iter().enumerate() {
                            ui.cv.fill_rrect(
                                rect(r.right() - 17. + j as f32 * 4., center - h / 2., 2.5, h),
                                1.25,
                                green,
                            );
                        }
                    } else if p.muted || p.streaming {
                        icon(
                            ui,
                            th,
                            rect(
                                r.right() - 18.,
                                r.cy() - if spacious { 1.5 } else { 12.5 },
                                18.,
                                25.,
                            ),
                            if p.muted { "\u{E74F}" } else { "\u{E7F4}" },
                            11.,
                            false,
                        );
                    }
                    if ui.contains_mouse(r) && !speaker_jump {
                        let status = if p.muted {
                            "Muted"
                        } else if active {
                            "Speaking"
                        } else {
                            "In call"
                        };
                        detail = Some(format!(
                            "{} · {}{}",
                            p.name,
                            status,
                            if p.streaming {
                                " · Sharing screen"
                            } else {
                                ""
                            }
                        ));
                    }
                }
            } else if panel.tab == 1 {
                detail = panel.draw_chat(ui, th, area, slots);
            } else {
                for (i, line) in cx
                    .settings
                    .call_replies
                    .iter()
                    .skip(panel.offset)
                    .take(4)
                    .enumerate()
                {
                    let r = rect(
                        x + (i % 2) as f32 * 200.,
                        area.y + (i / 2) as f32 * 39.,
                        196.,
                        35.,
                    );
                    if capsule(ui, th, mix(id("dc.reply"), i as u64), r, line, Tone::Plain).clicked
                        && !busy
                    {
                        self.message = line.clone();
                        ui.edit_state(id("calls.message")).to_end(&self.message);
                        ui.set_focus(id("calls.message"));
                        cx.cmds.push(Cmd::WantKeyboard(true));
                    }
                }
            }
        }
        let enter = ui
            .input
            .keys
            .iter()
            .any(|k| k.vk == pixo_ui::vk::ENTER && !k.repeat && !k.alt && !k.ctrl && !k.shift);
        let response = field(
            ui,
            th,
            id("calls.message"),
            rect(x, y + 121., 310., 28.),
            &mut self.message,
            &t("Write a reply"),
        );
        if response.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
        }
        let send = button(
            ui,
            th,
            id("dc.send"),
            rect(x + 316., y + 121., 88., 28.),
            "\u{E724}",
            if busy { "Sending" } else { "Send" },
            ready && !busy && !self.message.trim().is_empty(),
        )
        .clicked;
        let hint = if busy {
            "Checking Discord…"
        } else if self.until > time::tick_ms() {
            &self.note
        } else if many && !ready {
            "Choose a destination to send your draft."
        } else if let Some(info) = detail.as_deref() {
            info
        } else if ready {
            "Enter sends to the chat above · Sync to change"
        } else if panel.last.is_none() {
            "Checking the open chat…"
        } else {
            "Show the message box in Discord to connect."
        };
        ui.cv.text(
            hint,
            rect(x, y + 149., footer_width, 20.),
            &th.text_dim(11.).middle().trim(),
        );
        if !busy && (send || (response.submitted && enter)) {
            let body = self.message.trim();
            if !ready {
                self.note("Check the chat in Discord, then Sync");
            } else if body.is_empty()
                || body.chars().any(char::is_control)
                || body.encode_utf16().count() > 2000
            {
                self.note("Check your reply");
            } else if let Some(dest) = panel.pinned.clone() {
                let text = body.to_owned();
                self.send_discord(dest, text);
                if self.job.is_some() {
                    ui.set_focus(0);
                    cx.cmds.push(Cmd::WantKeyboard(false));
                }
            }
        }
    }
}
#[cfg(test)]
impl Panel {
    pub(super) fn preview(&mut self, tab: usize) {
        self.tab = tab;
        self.room.people = [
            "Mina", "Kai", "Sofia", "Ravi", "Luna", "Sam", "Ari", "Mateo", "Ash", "Eva", "Alex",
            "Jordan",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, n)| room::Person {
            name: n.to_owned(),
            speaking: matches!(i, 0 | 4 | 11),
            muted: i == 3,
            streaming: i == 1,
        })
        .collect();
        self.room.lines = vec![
            "Mina\t8:43 PM\tReady for round two? 🎉".into(),
            "Jo\t8:42 PM\tMatch details.pdf\tfile".into(),
            "Kai\t8:41 PM\tI'll set up the lobby.".into(),
            "Zoe\t8:40 PM\tI'm online!".into(),
            "Ravi\t8:39 PM\tSee you soon".into(),
        ];
    }
}

#[test]
fn crowded_room_keeps_active_speakers_reachable() {
    let mut members: Vec<_> = (0..256)
        .map(|i| room::Person {
            name: format!("Member {i}"),
            speaking: matches!(i, 0 | 5 | 19 | 255),
            muted: i == 5,
            streaming: i == 19,
        })
        .collect();
    let (names, target) = active_summary(&members, 0).unwrap();
    assert_eq!(target, 18);
    assert_eq!(active_summary(&members, 18).unwrap().1, 252);
    assert_eq!(active_summary(&members, 252).unwrap().1, 0);
    assert_eq!(names, "Member 0, Member 19 +1");
    members[0].speaking = false;
    assert_eq!(active_summary(&members, 18).unwrap().1, 252);
    assert_eq!(page_start(252, PEOPLE_PER_PAGE, 2), 0);
    assert_eq!(page_start(252, PEOPLE_PER_PAGE, 0), 0);
    assert_eq!(page_start(252, PEOPLE_PER_PAGE, 11), 9);
}

#[test]
fn expired_send_releases_controls_without_clearing_or_retrying() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(440, 216, 1.).unwrap();
    let mut page = CallsPage::sample();
    page.sheet = Sheet::Discord;
    page.message = "keep this".into();
    page.chat.pending_draft = Some(page.message.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    page.job = Some(rx);
    page.discord.send_started = Some(Instant::now() - SEND_LIMIT);
    let token = Arc::downgrade(&page.discord.lifetime);
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, 0.);
    let th = pixo_kit::Theme::for_key("mono", 12);
    let mut cx = Cx {
        th: &th,
        settings: &mut Settings::default(),
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
    surface.end(&g, ui.end()).unwrap();
    assert!(page.job.is_none() && page.chat.pending_draft.is_none());
    assert_eq!(page.message, "keep this");
    assert!(token.upgrade().is_none());
    assert!(tx.send("Submitted · check delivery in app").is_err());
}

#[test]
fn delayed_scans_do_not_restore_stale_rosters() {
    let mut panel = Panel::default();
    panel.preview(0);
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Some(std::mem::take(&mut panel.room))).unwrap();
    panel.scan = Some(Scan {
        rx,
        started: Instant::now() - MAX_AGE,
        preview: None,
    });
    let wake: Wake = Arc::new(|| {});
    panel.poll(&wake, true);
    assert!(!panel.ready() && panel.room.people.is_empty());
    assert!(panel.scan.is_none());
}

#[test]
#[ignore = "Read-only Discord snapshot. No services are installed in this offscreen page."]
fn enter_dispatches_once_and_changed_destination_keeps_text() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(440, 216, 1.).unwrap();
    let mut state = pixo_ui::UiState::default();
    let mut page = CallsPage::sample();
    assert!(page.svc.is_none());
    // Exercise the actual background reader, including a failed first pass.
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(None).unwrap();
    page.discord.scan = Some(Scan {
        rx,
        started: Instant::now(),
        preview: None,
    });
    let (signal, signal_rx) = std::sync::mpsc::channel();
    let wake: Wake = Arc::new(move || {
        let _ = signal.send(());
    });
    page.discord.poll(&wake, true);
    assert!(!page.discord.ready());
    page.discord.refresh = 0;
    page.discord.poll(&wake, true);
    signal_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    page.discord.poll(&wake, true);
    assert!(
        page.discord.ready(),
        "Select a single writable Discord chat for this probe"
    );
    eprintln!(
        "Panel linked, {} participants",
        page.discord.room.people.len()
    );
    let saved = page.discord.pinned.clone().unwrap();
    page.discord
        .pinned
        .as_mut()
        .unwrap()
        .name
        .push_str(" (other)");
    page.discord.bind_target(false);
    assert!(
        !page.discord.ready(),
        "a typed draft must never follow a change"
    );
    page.discord.bind_target(true);
    assert!(page.discord.ready() && page.discord.pinned.as_ref().unwrap().same(&saved));
    page.discord.tab = 1;
    page.discord.refresh = 0;
    page.discord.poll(&wake, true);
    signal_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    page.discord.poll(&wake, true);
    assert!(page.discord.ready());
    eprintln!(
        "Chat linked. Visible rows: {}",
        page.discord.room.lines.len()
    );
    // Simulate a reply from the previous chat arriving after the selection changed.
    let mut previous = saved.clone();
    previous.name.push_str(" (old)");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut snapshot = std::mem::take(&mut page.discord.room);
    snapshot.lines = vec!["stale row".into()];
    tx.send(Some(snapshot)).unwrap();
    page.discord.scan = Some(Scan {
        rx,
        started: Instant::now(),
        preview: Some(previous),
    });
    page.discord.poll(&wake, false);
    assert!(page.discord.room.lines.is_empty());
    page.discord.pinned = None;
    page.discord.bind_target(false);
    assert!(
        !page.discord.ready(),
        "draft entered before first link must wait for destination choice"
    );
    page.discord.pinned = Some(saved);
    page.message = "Local draft".into();
    page.sheet = Sheet::Discord;
    let th = pixo_kit::Theme::for_key("neon", 12);
    let mut cx = Cx {
        th: &th,
        settings: &mut Settings::default(),
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    for step in 0..4 {
        page.note.clear();
        if step == 3 {
            page.discord.room.targets.clear();
        }
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.keys.push(pixo_ui::KeyPress {
            vk: pixo_ui::vk::ENTER,
            ctrl: false,
            alt: false,
            shift: step == 2,
            repeat: step == 1,
        });
        let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, step as f64);
        ui.set_focus(id("calls.message"));
        page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
        surface.end(&g, ui.end()).unwrap();
        // Without services dispatch stops before spawning a sender.
        match step {
            0 => assert_eq!(page.note, t("Discord unavailable")),
            3 => assert_eq!(page.note, t("Check the chat in Discord, then Sync")),
            _ => assert!(page.note.is_empty()),
        }
        assert_eq!(page.message, "Local draft");
        assert!(page.job.is_none());
    }
}

#[test]
fn voice_indicator_keeps_a_visible_static_fallback() {
    assert_ne!(voice_bars(Some(0.)), voice_bars(Some(0.1)));
    assert_eq!(voice_bars(None), [7., 14., 9.]);
    for tick in 0..300 {
        assert!(voice_bars(Some(tick as f32 / 45.))
            .into_iter()
            .all(|h| (3.5..=14.5).contains(&h)));
    }
}

#[test]
fn long_message_reader_scrolls_and_preserves_the_reply() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(440, 216, 1.).unwrap();
    let mut page = CallsPage::sample();
    page.sheet = Sheet::Discord;
    page.message = "Draft".into();
    page.discord.preview(1);
    page.discord.reading = Some(format!(
        "Mina\t8:43 PM\t{}",
        "Meet at the northern gate after the second round. ".repeat(30)
    ));
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    let th = pixo_kit::Theme::for_key("mono", 12);
    let mut cx = Cx {
        th: &th,
        settings: &mut Settings::default(),
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    let mut cv = surface.begin(&g);
    cv.fill_rect(rect(0., 0., 440., 216.), &th.body);
    let mut ui = Ui::begin(cv, &mut input, &mut state, 0.);
    page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
    surface.end(&g, ui.end()).unwrap();
    let scroll = state.scroll(id("dc.read.scroll"));
    assert!(scroll.content > scroll.viewport * 2.);
    if let Some(dir) = std::env::var_os("PIXO_CALLS_PREVIEW") {
        surface
            .save_png(&g, &std::path::PathBuf::from(dir).join("reader.png"))
            .unwrap();
    }
    assert!(page.discord.close_reader());
    assert_eq!(page.message, "Draft");
    assert_eq!(page.discord.tab, 1);
}

#[test]
fn chat_rows_keep_unstructured_text() {
    assert_eq!(chat_parts("hello"), ("", "", "hello", ""));
    assert_eq!(
        chat_parts("Kai\t9:11 PM\thello"),
        ("Kai", "9:11 PM", "hello", "")
    );
}

#[test]
fn chat_attachments_use_only_visible_frames() {
    let mut p = Panel::default();
    p.room.lines = vec![
        "hello 🌙".into(),
        "Kai\t12:30\treview.pdf\tfile".into(),
        "Lee\t12:29\t🌈\tgif".into(),
    ];
    p.room.media = vec![
        None,
        None,
        Some(room::Thumbnail {
            width: 1,
            height: 1,
            bgra: vec![0, 0, 0, 255],
        }),
    ];

    assert_eq!(chat_parts(&p.room.lines[2]), ("Lee", "12:29", "🌈", "gif"));
    assert!(p.live_media());
    p.offset = 2;
    assert!(p.live_media());
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(404, 53, 1.).unwrap();
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, 0.);
    let th = pixo_kit::Theme::for_key("mono", 12);
    p.draw_chat(&mut ui, &th, rect(0., 0., 404., 53.), 2);
    surface.end(&g, ui.end()).unwrap();
    assert!(p.thumbnails[0].is_some());
    p.reduce_motion = true;
    assert!(!p.live_media());
    p.clear_chat();
    assert!(p.room.media.is_empty());
    assert!(p.thumbnails[0].is_none());
}
