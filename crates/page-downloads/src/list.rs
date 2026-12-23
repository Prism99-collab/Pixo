use super::*;
use pixo_kit::{circle_button_in, fill_shape, Theme};
use pixo_ui::{pt, rgb, Color, Fit, Paint, Stroke, TextStyle};

fn style(kind: Kind, th: &Theme) -> (&'static str, Color) {
    let (glyph, hue) = match kind {
        Kind::Video => ("\u{E714}", 0xFF7A6B),
        Kind::Audio => ("\u{E8D6}", 0xB794FF),
        Kind::Images => ("\u{EB9F}", 0x4FD1C5),
        Kind::Page => ("\u{E774}", 0xF5C26B),
        Kind::File => ("\u{E8A5}", 0x6AB0FF),
    };
    (glyph, if th.is_neon() { th.accent } else { rgb(hue) })
}
fn detail(j: &Job, s: &Settings) -> String {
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
                                Some(f) => format!("{:.0}% · {done} / {}", f * 100., grab::size_text(st.total as f64)),
                                None => done,
                            }
                        }
                    };
                    return format!("{name} · {status}");
                }
                Stage::None => {}
            }
            let mut parts = Vec::new();
            if j.mode == Mode::Images && st.total > 0 {
                parts.push(format!("{} / {}", st.done.max(0), st.total));
            } else {
                if let Some(p) = st.fraction() {
                    parts.push(format!("{:.0}%", 100. * p));
                }
                if st.total > 0 {
                    parts.push(grab::size_text(st.total as f64));
                } else if st.done > 0 {
                    parts.push(grab::size_text(st.done as f64));
                }
                if st.speed > 0. {
                    parts.push(format!("{}/s", grab::size_text(st.speed)));
                }
            }
            if st.eta >= 0. {
                parts.push(grab::time_left_text(st.eta));
            }
            if parts.is_empty() {
                parts.push(t("Starting…"));
            }
            parts.join("  ·  ")
        }
    }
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
    fn check_results(&mut self, top: f32, height: f32, y: f32, now: f64) {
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
        if now < self.next_check {
            return;
        }
        self.next_check = now + 4.;
        self.missing
            .retain(|id| self.snap.jobs.iter().any(|j| &j.id == id));
        let files: Vec<_> = self
            .snap
            .jobs
            .iter()
            .enumerate()
            .filter_map(|(i, j)| {
                let row = y + i as f32 * 56.;
                (row + 52. > top
                    && row < top + height
                    && j.status == Status::Done
                    && !j.file.is_empty())
                .then(|| (j.id, j.file.clone()))
            })
            .collect();
        if files.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.checking = Some(rx);
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let result = files
                .into_iter()
                .map(|(id, path)| (id, matches!(Path::new(&path).try_exists(), Ok(false))))
                .collect();
            if tx.send(result).is_ok() {
                wake();
            }
        });
    }
    pub(super) fn list(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        self.thumbs.poll(ui);
        let now = ui.st.time;
        if self.snap.running > 0 && now - self.last_sample >= 0.5 {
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
                values.push_back(j.state.speed.max(0.));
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
            let hint = if self.snap.loaded {
                empty(Mode::from_key(&cx.settings.dl_kind))
            } else {
                "Loading…"
            };
            let mid = (r.bottom() + y) * 0.5;
            ui.cv.text(
                "\u{E896}",
                rect(r.x, mid - 27., r.w, 21.),
                &TextStyle::icon(17., th.accent),
            );
            let area = rect(r.x + 5., mid + 2., r.w - 10., 25.);
            let label = t(hint);
            ui.cv
                .text(&label, area, &th.text_dim(11.).middle().center().trim());
            let hit = ui.interact(id("dl.tip"), area);
            ui.tip(&hit, area, &label);
        }
        self.check_results(top, r.h, y, now);
        for i in 0..self.snap.jobs.len() {
            if y + 52. > top && y < top + r.h {
                let j = self.snap.jobs[i].clone();
                self.row(ui, cx, rect(r.x, y, r.w - 6., 52.), &j);
            }
            y += 56.;
        }
        let content = (y - r.y - 4.).max(0.);
        ui.scroll_end(sid, r, content, &Paint::from(th.dim.a(0.45)));
    }
    fn row(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, j: &Job) {
        let th = cx.th;
        let key = mix(id("dl.row"), j.id);
        let (glyph, color) = style(j.kind, th);
        let active = j.status == Status::Running;
        let gone = j.status == Status::Done && self.missing.contains(&j.id);
        let choose_version = j.status == Status::Failed && j.mode == Mode::Audio
            && grab::spotify::track_url(&j.url).is_some();
        let buttons: &[Action] = if gone {
            actions(Status::Stopped)
        } else if choose_version {
            &[Action::Versions, Action::Retry, Action::Remove]
        } else {
            actions(j.status)
        };
        let controls = buttons.len() as f32 * 26.;
        let hit = ui.interact(key, rect(r.x, r.y, r.w - controls - 6., r.h));
        if hit.hovered && (choose_version || (j.status == Status::Done && !gone)) {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        let hot = ui.feedback(mix(key, 88), &hit, 0.78);
        fill_shape(ui, th, r, th.radius(11.), th.ink.a(0.048 + hot * 0.045));
        let pic = rect(r.x + 8., r.cy() - 17., 36., 34.);
        if self.visible && !gone && j.status == Status::Done
            && (j.thumb.is_empty() || (j.count == 0 && matches!(j.kind, Kind::Video | Kind::Audio) && j.duration <= 0.))
            && !self.asked.contains(&j.id)
            && self.grab.as_ref().is_some_and(|g| self.thumbs.backfill(g, j.id, &self.wake))
        {
            self.asked.insert(j.id);
        }
        let image = self.thumbs.get(&j.thumb, &self.wake);
        let alpha = image.map_or(0., |(_, at)| {
            if ui.st.reduce_motion { 1. } else {
                pixo_ui::Ease::OutCubic.at(((ui.st.time - at) / 0.14).clamp(0., 1.) as f32)
            }
        });
        if alpha < 1. {
            fill_shape(ui, th, pic, th.radius(8.), color.a(0.13 * (1. - alpha)));
            ui.cv.text(glyph, pic, &TextStyle::icon(15., color.fade(1. - alpha)));
        }
        if let Some((img, _)) = image {
            ui.cv.image(img, pic, th.radius(7.), alpha, Fit::Cover);
            if alpha < 1. { ui.animate(); }
        }
        let x = pic.right() + 10.;
        let end = r.right() - controls - 8.;
        let title = if active && !j.state.title.is_empty() {
            &j.state.title
        } else if j.title.is_empty() {
            &j.url
        } else {
            &j.title
        };
        let detail = if gone {
            t("Moved or deleted since")
        } else {
            detail(j, cx.settings)
        };
        ui.tip(&hit, r, &format!("{title}\n{detail}"));
        let detail = if choose_version && hit.hovered {
            t("Choose a matching recording")
        } else {
            detail
        };
        ui.cv.text(
            title,
            rect(x, r.y + 5., end - x, 18.),
            &th.text(12.)
                .semibold()
                .middle()
                .trim()
                .color(if gone { th.dim } else { th.ink }),
        );
        let spark = active && self.samples.get(&j.id).is_some_and(|s| s.len() > 1);
        let mut text = th.text_dim(10.5).middle().trim();
        if j.status == Status::Failed {
            text = text.color(th.c(rgb(0xFF7A6B)));
        }
        ui.cv.text(
            &detail,
            rect(x, r.y + 24., end - x - if spark { 50. } else { 0. }, 17.),
            &text,
        );
        if active {
            let track = rect(x, r.y + 44., end - x, 2.);
            ui.cv.fill_rrect(track, 1., th.line);
            if let Some(f) = j.state.fraction() {
                let progress = ui.tween(mix(key, 65), f as f32, 0.22, pixo_ui::Ease::OutCubic);
                if progress > 0. {
                    ui.cv
                        .fill_rrect(rect(x, track.y, track.w * progress, 2.), 1., color);
                }
            } else {
                let pos = if ui.st.reduce_motion {
                    0.5
                } else {
                    ui.animate();
                    (ui.st.time as f32 * 3.).sin() * 0.5 + 0.5
                };
                ui.cv.fill_rrect(
                    rect(x + track.w * 0.75 * pos, track.y, track.w * 0.25, 2.),
                    1.,
                    color,
                );
            }
            if spark {
                let values = &self.samples[&j.id];
                let peak = values.iter().copied().fold(1., f64::max);
                let mut prev = None;
                for (i, v) in values.iter().enumerate() {
                    let p = pt(
                        end - 44. + 44. * i as f32 / (values.len() - 1) as f32,
                        r.y + 38. - (v / peak) as f32 * 11.,
                    );
                    if let Some(q) = prev {
                        ui.cv.line(q, p, color, &Stroke::round(1.25));
                    }
                    prev = Some(p);
                }
            }
        }
        if choose_version && hit.clicked && self.grab.is_some() {
            self.keyboard(ui, cx, false);
            self.sources = Some(sources::Picker::start(&j.url, self.wake.clone()));
            return;
        }
        let Some(g) = &self.grab else {
            for (i, action) in buttons.iter().enumerate() {
                ui.cv.text(
                    action.info().0,
                    rect(end + 3. + i as f32 * 26., r.cy() - 13., 26., 26.),
                    &TextStyle::icon(11., th.dim),
                );
            }
            return;
        };
        if j.status == Status::Done && !gone && !j.file.is_empty() {
            if hit.pressed {
                self.drag = None;
            }
            if hit.held && self.drag != Some(j.id) && hit.drag_total.x.hypot(hit.drag_total.y) > 5.
            {
                self.drag = Some(j.id);
                cx.cmds.push(Cmd::DragFiles(vec![PathBuf::from(&j.file)]));
            }
            if hit.clicked && self.drag != Some(j.id) {
                grab::open_result(Path::new(&j.file), false);
            }
        }
        for (i, action) in buttons.iter().enumerate() {
            let (icon, hint) = action.info();
            let b = rect(end + 3. + i as f32 * 26., r.cy() - 13., 26., 26.);
            let tint = match action {
                Action::Stop => th.c(rgb(0xF0B24A)),
                Action::Retry | Action::Open | Action::Versions => color,
                _ => th.dim,
            };
            let button = circle_button_in(ui, th, mix(key, 10 + i as u64), b, icon, 11., tint);
            ui.tip(&button, b, &t(hint));
            if button.clicked {
                pixo_sound::play("Tap");
                match action {
                    Action::Stop => g.stop(j.id),
                    Action::Open => grab::open_result(Path::new(&j.file), false),
                    Action::Reveal => grab::open_result(Path::new(&j.file), true),
                    Action::Retry if gone => {
                        // Preserve the original format even if the user changed the default.
                        let mut settings = cx.settings.clone();
                        settings.dl_kind = j.mode.key().into();
                        if g.start(&j.url, &settings).is_some() {
                            g.dismiss(j.id);
                            ui.st.scroll(id("dl.history")).jump(0.);
                        }
                    }
                    Action::Retry => g.retry(j.id, cx.settings),
                    Action::Versions => {
                        self.keyboard(ui, cx, false);
                        self.sources = Some(sources::Picker::start(&j.url, self.wake.clone()));
                        return;
                    }
                    Action::Remove => {
                        g.dismiss(j.id);
                        self.clipboard = None;
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
        job.kind = Kind::Images;
        assert!(detail(job, &settings).starts_with(&format!("3 {}", t("Images"))));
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
