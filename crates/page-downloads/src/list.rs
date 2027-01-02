use super::*;
use pixo_kit::{circle_button_in, fill_shape, Theme};
use pixo_ui::{pt, rgb, stop, Color, Fit, Paint, Stroke, TextStyle};

// Drawing and file checks must agree on partly visible rows, including
// when the clipboard suggestion shifts the start of the history.
fn visible_rows(top: f32, height: f32, y: f32, len: usize) -> std::ops::Range<usize> {
    let first = (((top - y + 4.) / 56.).floor() as usize).min(len);
    let end = (((top + height - y) / 56.).ceil() as usize).min(len);
    first..end.max(first)
}

#[test]
fn viewport_skips_history_and_excludes_the_gap() {
    assert_eq!(visible_rows(0., 112., 0., 12), 0..2);
    assert_eq!(visible_rows(52., 4., 0., 12), 1..1);
    assert_eq!(visible_rows(51.5, 5., 0., 12), 0..2);
    assert_eq!(visible_rows(0., 34., 34., 12), 0..0);
    assert_eq!(visible_rows(56034., 90., 34., 2500), 1000..1002);
    assert_eq!(visible_rows(56034., 90., 34., 1), 1..1);
}

pub(super) fn style(kind: Kind, th: &Theme) -> (&'static str, Color) {
    let (glyph, hue) = match kind {
        Kind::Video => ("\u{E714}", 0xFF7A6B),
        Kind::Audio => ("\u{E8D6}", 0xB794FF),
        Kind::Images => ("\u{EB9F}", 0x4FD1C5),
        Kind::Page => ("\u{E774}", 0xF5C26B),
        Kind::File => ("\u{E8A5}", 0x6AB0FF),
    };
    (
        glyph,
        if th.is_neon() {
            th.accent.mix(th.ink, 0.35)
        } else {
            th.c(rgb(hue))
        },
    )
}
pub(super) fn detail(j: &Job, s: &Settings) -> String {
    match j.status {
        Status::Failed => {
            if j.error.is_empty() {
                t("Failed")
            } else {
                j.error.clone()
            }
        }
        Status::Stopped => t("Stopped"),
        Status::Waiting => t("Waiting"),
        Status::Done => {
            let mut parts = Vec::new();
            if j.count > 0 {
                let unit = match (j.kind, j.count) {
                    (Kind::Audio, 1) => "Song",
                    (Kind::Audio, _) => "Songs",
                    (Kind::Video, 1) => "Video",
                    (Kind::Video, _) => "Videos",
                    _ => "Images",
                };
                parts.push(format!("{} {}", j.count, t(unit)));
            }
            if j.height > 0 {
                parts.push(format!("{}p", j.height));
            }
            if j.duration > 0. {
                parts.push(grab::length_text(j.duration));
            }
            if j.size > 0 {
                parts.push(grab::size_text(j.size as f64));
            }
            if parts.is_empty() {
                parts.push(t("Done"));
            }
            parts.join("  ·  ")
        }
        Status::Running => {
            let st = &j.state;
            match st.stage {
                Stage::Read => return t("Reading the page…"),
                Stage::FindSong => return t("Finding a recording…"),
                Stage::TagSong => return t("Saving song details…"),
                Stage::Page => return t("Drawing the page…"),
                Stage::Join => return t("Joining picture and sound…"),
                Stage::Audio => {
                    return t("Making the {0}…").replace("{0}", &s.dl_audio.to_uppercase())
                }
                Stage::Tools(tool, step) => {
                    use pixo_tools::heavy::{Step, Tool};
                    let name = match tool {
                        Tool::YtDlp => "yt-dlp",
                        Tool::Ffmpeg => "FFmpeg",
                        Tool::QuickJs => "QuickJS",
                    };
                    let status = match step {
                        Step::Waiting => t("Waiting its turn"),
                        Step::Checking | Step::Verifying => t("Checking…"),
                        Step::Unpacking => t("Installing…"),
                        Step::Downloading => {
                            let done = grab::size_text(st.done.max(0) as f64);
                            match st.fraction() {
                                Some(f) => format!(
                                    "{} · {done} / {}",
                                    percentage(f as f32, st),
                                    grab::size_text(st.total as f64)
                                ),
                                None => done,
                            }
                        }
                    };
                    return format!("{name} · {status}");
                }
                Stage::None => {}
            }
            let line = transfer_line(j);
            match progress(j) {
                Some(f) => format!("{} · {line}", percentage(f, &j.state)),
                None => line,
            }
        }
    }
}
/// A finished transfer can still have its last byte count while it is converting.
fn progress(j: &Job) -> Option<f32> {
    if j.status == Status::Running
        && matches!(
            j.state.stage,
            Stage::None | Stage::Tools(_, pixo_tools::heavy::Step::Downloading)
        )
    {
        j.state.fraction().map(|v| v as f32)
    } else {
        None
    }
}

fn percentage(p: f32, st: &State) -> String {
    // For multi-gigabyte files the last few bytes can round up to 1.0.
    // Only the original counters can establish that the transfer finished.
    if st.total > 0 && st.done >= st.total {
        "100%".into()
    } else {
        format!("{}%", (p * 100.).round().min(99.) as u32)
    }
}

fn transfer_line(j: &Job) -> String {
    let st = &j.state;
    let mut parts = Vec::new();
    if j.mode == Mode::Images {
        if st.total > 0 {
            parts.push(format!("{} / {} {}", st.done.max(0), st.total, t("Images")));
        }
    } else {
        if st.done >= 0 && st.total > 0 {
            parts.push(format!(
                "{} / {}",
                grab::size_text(st.done as f64),
                grab::size_text(st.total as f64)
            ));
        } else if st.done > 0 {
            parts.push(grab::size_text(st.done as f64));
        }
        if st.speed.is_finite() && st.speed > 0. {
            parts.push(format!("{}/s", grab::size_text(st.speed)));
        }
    }
    if st.eta.is_finite() && st.eta > 0. {
        parts.push(pixo_core::loc::fmt(
            "{0} left",
            &[&grab::time_left_text(st.eta)],
        ));
    }
    if parts.is_empty() {
        t("Starting…")
    } else {
        parts.join("  ·  ")
    }
}

pub(super) fn title(j: &Job) -> &str {
    if j.status == Status::Running && !j.state.title.is_empty() {
        &j.state.title
    } else if !j.title.is_empty() {
        &j.title
    } else if !j.file.is_empty() {
        Path::new(&j.file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
    } else {
        j.url.split(['?', '#']).next().unwrap_or("")
    }
}

pub(super) fn versions(j: &Job) -> bool {
    matches!(j.status, Status::Failed | Status::Stopped)
        && j.mode == Mode::Audio
        && grab::spotify::track_url(&j.url).is_some()
}

fn empty(mode: Mode) -> &'static str {
    match mode {
        Mode::Auto => "Download anything here !",
        Mode::Video => "Public videos from YouTube, Facebook, Reddit and more",
        Mode::Audio => "The sound of a video or a song, as an MP3 or M4A with its cover",
        Mode::Images => "Every picture on a page, in a folder named after it",
        Mode::Page => "The page as it looks, saved as a PDF or an HTML file",
        Mode::File => "Whatever the link points to, as it is",
    }
}
#[derive(Clone, Copy)]
enum Action {
    Stop,
    Open,
    Reveal,
    Retry,
    Versions,
    Remove,
}
impl Action {
    // A job can finish between pointer down and up. Bind presses to the
    // action itself so the new occupant of the same slot cannot fire.
    fn control_id(self, row: pixo_ui::Id) -> pixo_ui::Id {
        mix(row, 10 + self as u64)
    }

    fn info(self) -> (&'static str, &'static str) {
        match self {
            Action::Stop => ("\u{E71A}", "Stop"),
            Action::Open => ("\u{E8A7}", "Open"),
            Action::Reveal => ("\u{E838}", "Show in its folder"),
            Action::Retry => ("\u{E72C}", "Try again"),
            Action::Versions => ("\u{E8F1}", "Choose a matching recording"),
            Action::Remove => ("\u{E711}", "Remove from the list (the file stays)"),
        }
    }
}
fn actions(status: Status) -> &'static [Action] {
    match status {
        Status::Waiting | Status::Running => &[Action::Stop],
        Status::Failed | Status::Stopped => &[Action::Retry, Action::Remove],
        Status::Done => &[Action::Open, Action::Reveal, Action::Remove],
    }
}
impl DownloadsPage {
    /// Check only visible results. A sleeping drive must not block the notch.
    pub(super) fn check_results(&mut self, ui: &mut Ui, rows: std::ops::Range<usize>) {
        let now = ui.st.time;
        if !self.visible || self.grab.is_none() {
            return;
        }
        if let Some(rx) = &self.checking {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(results) => {
                    for (id, gone) in results {
                        if gone {
                            self.missing.insert(id);
                        } else {
                            self.missing.remove(&id);
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {}
            }
            self.checking = None;
        }
        let candidates = self.snap.jobs[rows].iter()
            .filter(|j| j.status == Status::Done && !j.file.is_empty());
        // Let scrolling settle before probing a new set of files. Never
        // wait four seconds for the first result after a load or scroll.
        if !candidates.clone().map(|j| j.id).eq(self.check_ids.iter().copied()) {
            self.check_ids.clear();
            self.check_ids.extend(candidates.clone().map(|j| j.id));
            self.missing.retain(|id| self.check_ids.contains(id));
            self.next_check = now + 0.10;
        }
        if self.check_ids.is_empty() {
            return;
        }
        if now < self.next_check {
            ui.wake_in(self.next_check - now);
            return;
        }
        self.next_check = now + 4.;
        ui.wake_in(4.);
        let files: Vec<_> = candidates.map(|j| (j.id, j.file.clone())).collect();
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        if std::thread::Builder::new()
            .name("download-check".into())
            .spawn(move || {
                let result = files
                    .into_iter()
                    .map(|(id, path)| (id, matches!(Path::new(&path).try_exists(), Ok(false))))
                    .collect();
                if tx.send(result).is_ok() {
                    wake();
                }
            })
            .is_ok()
        {
            self.checking = Some(rx);
        }
    }
    pub(super) fn list(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        if self.visible { self.thumbs.poll(ui); }
        let now = ui.st.time;
        if self.visible && self.grab.is_some() && self.snap.running > 0 && now - self.last_sample >= 0.5 {
            self.last_sample = now;
            for j in self
                .snap
                .jobs
                .iter()
                .filter(|j| j.status == Status::Running)
            {
                let values = self.samples.entry(j.id).or_default();
                if values.len() >= 28 {
                    values.pop_front();
                }
                if j.state.speed >= 0. {
                    values.push_back(j.state.speed);
                } else {
                    values.clear();
                }
            }
            ui.wake_in(0.5);
        }
        let sid = id("dl.history");
        ui.scroll_begin(sid, r);
        let top = r.y + ui.st.scroll(sid).y;
        let mut y = r.y;
        if let Some((url, host)) = &self.offer {
            let b = rect(r.x, y, r.w - 6., 29.);
            let label = t("The link you copied · {0}").replace("{0}", host);
            if capsule(ui, th, id("dl.offer"), b, &label, Tone::Plain).clicked {
                self.submit(ui, cx, &url.clone(), false);
            }
            y += 34.;
        }
        if self.snap.jobs.is_empty() {
            let mode = Mode::from_key(&cx.settings.dl_kind);
            let hint = if self.snap.loaded {
                empty(mode)
            } else {
                "Loading…"
            };
            let glyph = match mode {
                Mode::Auto => "\u{E896}",
                Mode::Video => style(Kind::Video, th).0,
                Mode::Audio => style(Kind::Audio, th).0,
                Mode::Images => style(Kind::Images, th).0,
                Mode::Page => style(Kind::Page, th).0,
                Mode::File => style(Kind::File, th).0,
            };
            let mid = (r.bottom() + y) * 0.5;
            let icon = rect(r.cx() - 31., mid - 30., 62., 30.);
            pixo_kit::companion::illustration(ui, cx, icon, glyph);
            let label = t(hint);
            let text = th.text(11.5).wrap().line_height(14.).max_lines(2).middle().center().trim();
            let width = (ui.cv.measure(&label, &text, r.w - 10.).w + 18.).min(r.w - 10.);
            let area = rect(r.cx() - width * 0.5, mid + 2., width, 30.);
            let hit = ui.interact(id("dl.tip"), area);
            let hover = ui.fade(id("dl.tip.hover"), self.snap.loaded && hit.hovered, 0.13);
            ui.cv.text(&label, area, &text.color(th.ink.mix(th.accent, hover * 0.4)));
            if self.snap.loaded {
                ui.tip(&hit, area, &t("Paste a link or type a song"));
                if hit.hovered {
                    ui.cursor(pixo_ui::Cursor::Hand);
                }
                if hit.clicked && cx.current {
                    ui.set_focus(id("dl.url"));
                    self.keyboard(ui, cx, true);
                    ui.animate();
                }
            }
        }
        let visible = visible_rows(top, r.h, y, self.snap.jobs.len());
        self.check_results(ui, visible.clone());
        for i in visible {
            let j = self.snap.jobs[i].clone();
            self.row(ui, cx, rect(r.x, y + i as f32 * 56., r.w - 6., 52.), &j);
        }
        y += self.snap.jobs.len() as f32 * 56.;
        let content = (y - r.y - 4.).max(0.);
        ui.scroll_end(sid, r, content, &Paint::from(th.dim.a(0.45)));
    }
    pub(super) fn artwork(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        pic: Rect,
        j: &Job,
        gone: bool,
        large: bool,
    ) {
        let (glyph, color) = style(j.kind, th);
        let path = inspector::picture(j, gone);
        // Give the native decoder first chance at pictures. Only ask for a
        // separate preview if the user's codec can't display that format.
        let need_thumb = j.thumb.is_empty()
            && matches!(j.kind, Kind::Video | Kind::Audio | Kind::Images)
            && (path.is_empty() || self.thumbs.decode_failed(path));
        let need_media = j.count == 0
            && matches!(j.kind, Kind::Video | Kind::Audio)
            && (j.duration <= 0. || (j.kind == Kind::Video && j.height <= 0));
        if self.visible
            && !gone
            && j.status == Status::Done
            && (need_thumb || need_media)
            && !self.asked.contains(&j.id)
            && self
                .grab
                .as_ref()
                .is_some_and(|g| self.thumbs.backfill(g, j.id, &self.wake))
        {
            self.asked.insert(j.id);
        }
        let image = self.thumbs.get(path, &self.wake, self.visible);
        let alpha = image.map_or(0., |(_, at)| {
            if ui.st.reduce_motion {
                1.
            } else {
                pixo_ui::Ease::OutCubic.at(((ui.st.time - at) / 0.14).clamp(0., 1.) as f32)
            }
        });
        let radius = if large { 14. } else { 9. };
        fill_shape(
            ui,
            th,
            pic,
            radius,
            Paint::diagonal(&[stop(0., color.a(0.22)), stop(1., color.a(0.045))]),
        );
        if alpha < 1. {
            let mut symbol = pic;
            let tint = color.fade(1. - alpha);
            if large {
                let ext = Path::new(&j.file)
                    .extension()
                    .and_then(|e| e.to_str())
                    .filter(|e| {
                        j.count == 0 && e.len() <= 7 && e.chars().all(|v| v.is_ascii_alphanumeric())
                    });
                if let Some(ext) = ext {
                    symbol.y -= 9.;
                    ui.cv.text(
                        &ext.to_ascii_uppercase(),
                        rect(pic.x, pic.cy() + 14., pic.w, 17.),
                        &th.text(11.).semibold().middle().center().color(tint),
                    );
                }
            }
            ui.cv.text(
                glyph,
                symbol,
                &TextStyle::icon(if large { 31. } else { 16. }, tint),
            );
        }
        if let Some((img, _)) = image {
            ui.cv.image(
                img,
                pic,
                radius,
                alpha,
                if large { Fit::Contain } else { Fit::Cover },
            );
            if alpha < 1. {
                ui.animate();
            }
        }
    }

    fn row(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, j: &Job) {
        let th = cx.th;
        let key = mix(id("dl.row"), j.id);
        let (_, color) = style(j.kind, th);
        let active = j.status == Status::Running;
        let failed = j.status == Status::Failed;
        let gone = j.status == Status::Done && self.missing.contains(&j.id);
        let choose_version = versions(j);
        let buttons: &[Action] = if gone {
            actions(Status::Stopped)
        } else if choose_version {
            &[Action::Versions, Action::Retry, Action::Remove]
        } else {
            actions(j.status)
        };
        let end = r.right() - buttons.len() as f32 * 27. - 7.;
        let pic = rect(r.x + 7., r.cy() - 19., 40., 38.);
        let tile = ui.interact(mix(key, 91), rect(r.x, r.y, 51., r.h));
        // The title changes from Details to Open or Versions, too.
        let finished = j.status == Status::Done && !gone && !j.file.is_empty();
        let target = if finished { 81 } else if choose_version { 82 } else { 83 };
        let hit = ui.interact(mix(key, target), rect(r.x + 51., r.y, end - r.x - 51., r.h));
        if hit.hovered || tile.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        let hot = ui.feedback(mix(key, 88), &hit, 0.78);
        let zoom = ui.feedback(mix(key, 93), &tile, 0.65);
        let warn = th.c(rgb(0xFF937D));
        let tint = if failed || gone { warn } else { color };
        let opacity = if active {
            0.115
        } else if failed || gone {
            0.085
        } else {
            0.04
        };
        fill_shape(
            ui,
            th,
            r,
            11.,
            Paint::horizontal(&[
                stop(0., tint.a(opacity + hot * 0.05)),
                stop(1., th.ink.a(0.024 + hot * 0.04)),
            ]),
        );
        self.artwork(ui, th, pic, j, gone, false);
        if zoom > 0.01 {
            ui.cv.fill_rrect(pic, 8., Color::BLACK.a(0.5 * zoom));
            ui.cv
                .text("\u{E71E}", pic, &TextStyle::icon(14., Color::WHITE.a(zoom)));
        }
        if !active && zoom < 0.99 {
            let (mark, ink) = match j.status {
                Status::Done if !gone => ("\u{E73E}", th.c(rgb(0x58DFC1))),
                Status::Waiting => ("\u{E823}", th.dim),
                Status::Stopped => ("\u{E71A}", th.dim),
                _ => ("\u{E7BA}", warn),
            };
            let badge = rect(pic.right() - 11., pic.bottom() - 11., 14., 14.);
            ui.cv
                .fill_circle(badge.center(), 7., Color::BLACK.a(0.88 * (1. - zoom)));
            ui.cv
                .text(mark, badge, &TextStyle::icon(9., ink.fade(1. - zoom)));
        }
        let x = pic.right() + 11.;
        let title = title(j);
        let info = if gone {
            t("File moved or deleted")
        } else if active && matches!(j.state.stage, Stage::None) {
            transfer_line(j)
        } else {
            detail(j, cx.settings)
        };
        if tile.hovered {
            ui.tip(
                &tile,
                pic,
                &t(if finished {
                    "Preview file"
                } else {
                    "Download details"
                }),
            );
        }
        if hit.hovered {
            ui.tip(&hit, r, &format!("{title}\n{info}"));
        }
        let pct = if matches!(j.state.stage, Stage::None) {
            progress(j)
        } else {
            None
        };
        let note = if let Some(p) = pct {
            percentage(p, &j.state)
        } else if choose_version {
            t("Versions")
        } else if gone || failed {
            t("Details")
        } else {
            String::new()
        };
        let note_style = th.text(if pct.is_some() { 12. } else { 10.5 })
            .semibold().right().middle().trim().color(tint);
        // Keep moving percentages anchored, but give translated action
        // labels only the space they need. Leave a gap before the buttons.
        let text_end = end - 3.;
        let label_w = if note.is_empty() {
            0.
        } else if pct.is_some() {
            45.
        } else {
            ui.cv.measure(&note, &note_style, f32::INFINITY).w.ceil().min(95.) + 2.
        };
        ui.cv.text(
            title,
            rect(
                x,
                r.y + if active { 3. } else { 6. },
                text_end - x - label_w - if label_w > 0. { 7. } else { 0. },
                18.,
            ),
            &th.text(12.)
                .semibold()
                .middle()
                .trim()
                .color(if gone { th.dim } else { th.ink }),
        );
        if label_w > 0. {
            ui.cv.text(
                &note,
                rect(
                    text_end - label_w,
                    r.y + if active { 3. } else { 6. },
                    label_w,
                    18.,
                ),
                &note_style,
            );
        }
        let spark = active
            && matches!(j.state.stage, Stage::None)
            && self
                .samples
                .get(&j.id)
                .is_some_and(|s| s.len() > 1 && s.iter().any(|&n| n > 0.));
        let text = th.text_dim(10.5).middle().trim();
        ui.cv.text(
            &info,
            rect(
                x,
                r.y + if active { 21. } else { 26. },
                end - x - if spark { 50. } else { 0. },
                17.,
            ),
            &if failed || gone {
                text.color(warn)
            } else {
                text
            },
        );
        if active {
            Self::track(ui, th, rect(x, r.y + 41., end - x, 3.), j, color);
            if spark {
                let values = &self.samples[&j.id];
                let peak = values.iter().copied().fold(1., f64::max);
                let mut prev = None;
                for (i, v) in values.iter().enumerate() {
                    let p = pt(
                        end - 41. + 39. * i as f32 / (values.len() - 1) as f32,
                        r.y + 35. - (v / peak) as f32 * 12.,
                    );
                    if let Some(q) = prev {
                        ui.cv.line(q, p, color, &Stroke::round(1.25));
                    }
                    prev = Some(p);
                }
                if let Some(p) = prev {
                    ui.cv.fill_circle(p, 1.75, color);
                }
            }
        }
        if self.grab.is_some() && finished {
            for part in [&hit, &tile] {
                if part.pressed {
                    self.drag = None;
                }
                if part.held
                    && self.drag != Some(j.id)
                    && part.drag_total.x.hypot(part.drag_total.y) > 5.
                {
                    self.drag = Some(j.id);
                    cx.cmds.push(Cmd::DragFiles(vec![PathBuf::from(&j.file)]));
                }
            }
        }
        if (tile.clicked && self.drag != Some(j.id))
            || hit.right_clicked
            || (hit.clicked && !finished && !choose_version)
        {
            self.keyboard(ui, cx, false);
            self.inspect = Some(j.id);
            self.next_check = 0.;
            ui.st.scroll(id("dl.issue.scroll")).jump(0.);
            ui.animate();
            if self.grab.is_some() {
                pixo_sound::play("Tap");
            }
            return;
        }
        if self.grab.is_some() && hit.clicked && self.drag != Some(j.id) {
            if choose_version {
                self.versions(ui, cx, j);
            } else if finished {
                grab::open_result(Path::new(&j.file), false);
            }
        }
        for (i, action) in buttons.iter().enumerate() {
            let (icon, hint) = action.info();
            let b = rect(end + 3. + i as f32 * 27., r.cy() - 13., 26., 26.);
            let tint = match action {
                Action::Stop => th.c(rgb(0xF0B24A)),
                Action::Retry | Action::Open | Action::Versions => color,
                _ => th.dim,
            };
            let button = circle_button_in(ui, th, action.control_id(key), b, icon, 11., tint);
            ui.tip(&button, b, pixo_core::loc::tr(hint));
            if button.clicked {
                let Some(g) = &self.grab else { return };
                pixo_sound::play("Tap");
                match action {
                    Action::Stop => g.stop(j.id),
                    Action::Open if finished => grab::open_result(Path::new(&j.file), false),
                    Action::Reveal if finished => grab::open_result(Path::new(&j.file), true),
                    Action::Open | Action::Reveal => {}
                    Action::Retry => self.retry(ui, cx, j, gone),
                    Action::Versions => self.versions(ui, cx, j),
                    Action::Remove => {
                        g.dismiss(j.id);
                        ui.st.control_cue = Some("Eat");
                        self.clipboard = None;
                    }
                }
            }
        }
    }

    pub(super) fn track(ui: &mut Ui, th: &Theme, track: Rect, j: &Job, color: Color) {
        ui.cv.fill_rrect(track, track.h / 2., th.track);
        if let Some(p) = progress(j) {
            pixo_kit::motion::transfer(ui, mix(id("dl.progress"), j.id), track, p, color.mix(th.accent, 0.12));
            return;
        }
        let (x, w) = {
            let pos = if ui.st.reduce_motion {
                0.5
            } else {
                ui.animate();
                (ui.st.time as f32 * 3.).sin() * 0.5 + 0.5
            };
            (track.x + track.w * 0.75 * pos, track.w * 0.25)
        };
        if w > 0. {
            ui.cv.fill_rrect(
                rect(x, track.y, w, track.h),
                (track.h / 2.).min(w / 2.),
                Paint::horizontal(&[
                    stop(0., color.mix(th.accent, 0.32)),
                    stop(1., color.mix(th.ink, 0.18)),
                ]),
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_downloads_focus_the_input_without_submitting() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(396, 113, 1.).unwrap();
        let th = Theme::for_key("neon", 12);
        let mut page = DownloadsPage::sample();
        page.snap.jobs.clear();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let mut cmds = Vec::new();
        for i in 0..3 {
            input.mouse_in = true;
            input.mouse = pt(198., 72.);
            input.down[0] = i == 1;
            input.pressed[0] = i == 1;
            input.released[0] = i == 2;
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64 / 30.);
            page.list(&mut ui, &mut Cx {
                th: &th, current: true, settings: &mut Settings::default(),
                cmds: &mut cmds, menu: &mut Default::default(),
            }, rect(0., 0., 396., 113.));
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(st.focus, id("dl.url"));
        assert_eq!(cmds, [Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        assert!(page.snap.jobs.is_empty());
    }
    #[test]
    fn replacing_stop_during_a_click_cannot_trigger_a_new_action() {
        let row = id("test.download");
        let stop = Action::Stop.control_id(row);
        for status in [Status::Done, Status::Failed, Status::Stopped] {
            for action in actions(status) {
                assert_ne!(action.control_id(row), stop);
            }
        }
    }

    #[test]
    fn setup_reports_the_tool_and_its_actual_progress() {
        use pixo_tools::heavy::{Step, Tool};
        let mut page = DownloadsPage::sample();
        let job = &mut page.snap.jobs[0];
        job.status = Status::Running;
        job.state.stage = Stage::Tools(Tool::Ffmpeg, Step::Downloading);
        job.state.done = 32 * 1024 * 1024;
        job.state.total = 64 * 1024 * 1024;
        let s = Settings::default();
        let line = detail(job, &s);
        assert!(line.contains("FFmpeg") && line.contains("50%") && line.contains("32"));
        job.state.total = -1;
        assert!(detail(job, &s).contains("32"));
    }
    #[test]
    fn modes_cycle_both_ways() {
        let mut settings = Settings::default();
        settings.dl_quality = "best".into();
        cycle(&mut settings, false);
        assert_eq!(settings.dl_quality, "480");
        cycle(&mut settings, true);
        assert_eq!(settings.dl_quality, "best");
        settings.dl_kind = "file".into();
        assert!(opt(&settings).is_none());
        settings.dl_kind = "audio".into();
        settings.dl_audio = "mp3".into();
        cycle(&mut settings, true);
        assert_eq!(settings.dl_audio, "m4a");
        cycle_for(&mut settings, Mode::Video, true);
        assert_eq!(option_for(&settings, Mode::Video).as_deref(), Some("4K"));
        assert_eq!(settings.dl_kind, "audio");
        assert_eq!(settings.dl_audio, "m4a");
    }
    #[test]
    fn music_jobs_show_the_active_step_and_song_count() {
        let mut page = DownloadsPage::sample();
        let job = &mut page.snap.jobs[0];
        let settings = Settings::default();
        job.kind = Kind::Audio;
        job.status = Status::Running;
        job.state.stage = Stage::FindSong;
        assert_eq!(detail(job, &settings), t("Finding a recording…"));
        job.state.stage = Stage::TagSong;
        assert_eq!(detail(job, &settings), t("Saving song details…"));
        job.status = Status::Done;
        job.count = 3;
        assert!(detail(job, &settings).starts_with(&format!("3 {}", t("Songs"))));
        job.kind = Kind::Video;
        assert!(detail(job, &settings).starts_with(&format!("3 {}", t("Videos"))));
        job.kind = Kind::Images;
        assert!(detail(job, &settings).starts_with(&format!("3 {}", t("Images"))));
    }

    #[test]
    fn unknown_amount_and_conversion_never_report_a_fake_percent() {
        let mut job = Job {
            status: Status::Running,
            ..Job::default()
        };
        assert!(progress(&job).is_none());
        assert_eq!(transfer_line(&job), t("Starting…"));
        job.state.done = 4096;
        job.state.speed = f64::NAN;
        job.state.eta = f64::INFINITY;
        assert_eq!(transfer_line(&job), grab::size_text(4096.));
        job.state.total = 8_000_000_000;
        job.state.done = job.state.total - 1;
        assert_eq!(percentage(progress(&job).unwrap(), &job.state), "99%");
        job.state.done = job.state.total;
        assert_eq!(percentage(progress(&job).unwrap(), &job.state), "100%");
        job.state.stage = Stage::Join;
        assert!(progress(&job).is_none());
        job.state.stage = Stage::TagSong;
        assert!(progress(&job).is_none());
    }

    #[test]
    fn track_alternatives_require_a_single_track_and_an_interrupted_job() {
        let mut j = Job {
            mode: Mode::Audio,
            url: "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into(),
            ..Job::default()
        };
        for status in [Status::Done, Status::Waiting, Status::Running] {
            j.status = status;
            assert!(!versions(&j));
        }
        for status in [Status::Failed, Status::Stopped] {
            j.status = status;
            assert!(versions(&j));
        }
        j.url = j.url.replace("/track/", "/playlist/");
        assert!(!versions(&j));
    }

    #[test]
    fn isolated_preview_and_progress() {
        let page = DownloadsPage::sample();
        assert!(page.grab.is_none());
        assert!(detail(&page.snap.jobs[0], &Settings::default()).contains("58%"));
        assert!(matches!(actions(Status::Waiting), [Action::Stop]));
        assert!(matches!(
            actions(Status::Done),
            [Action::Open, Action::Reveal, Action::Remove]
        ));
        assert!(matches!(
            actions(Status::Failed),
            [Action::Retry, Action::Remove]
        ));
    }
}
