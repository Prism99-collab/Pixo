//! Inspect one stable queue ID. Rendering never opens the downloaded file.
use super::list::{detail, style, title, versions};
use super::*;
use pixo_ui::{rgb, TextStyle};

fn source(j: &Job) -> String {
    // Keep signed links and search queries out of the preview.
    grab::link_from_text(&j.url)
        .map(|l| l.site().to_owned())
        .unwrap_or_default()
}

fn folder(j: &Job) -> &str {
    let file = Path::new(&j.file);
    let dir = if j.count > 0 {
        Some(file)
    } else {
        file.parent()
    };
    dir.and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or("")
}

fn local_image(j: &Job) -> bool {
    j.status == Status::Done
        && j.count == 0
        && !j.file.starts_with(['\\', '/'])
        && Path::new(&j.file)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| {
                [
                    "jpg", "jpeg", "png", "webp", "gif", "bmp", "ico", "heic", "avif",
                ]
                .iter()
                .any(|e| s.eq_ignore_ascii_case(e))
            })
}

pub(super) fn picture(j: &Job, gone: bool) -> &str {
    if !j.thumb.is_empty() {
        &j.thumb
    } else if !gone && local_image(j) {
        &j.file
    } else {
        ""
    }
}

impl DownloadsPage {
    pub(super) fn close_inspector(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.keyboard(ui, cx, false);
        self.inspect = None;
        self.repair = None;
        self.next_check = 0.;
        ui.animate();
    }

    pub(super) fn versions(&mut self, ui: &mut Ui, cx: &mut Cx, j: &Job) {
        if self.grab.is_some() && versions(j) {
            self.close_inspector(ui, cx);
            self.sources = Some(sources::Picker::start(&j.url, self.wake.clone()));
        }
    }

    pub(super) fn retry(&mut self, ui: &mut Ui, cx: &mut Cx, j: &Job, gone: bool) {
        let Some(g) = &self.grab else { return };
        if gone || self.repair.is_some() {
            // Keep the old history record until the queue accepts the replacement.
            // A separate editor keeps an unrelated draft intact.
            let url = self.repair.as_deref().unwrap_or(&j.url).trim();
            let mut settings = cx.settings.clone();
            settings.dl_kind = j.mode.key().into();
            if url.is_empty() || g.start(url, &settings).is_none() {
                cx.cmds.push(Cmd::Notice {
                    glyph: "\u{E7BA}".into(),
                    title: t("Paste a link or type a song"),
                    sub: String::new(),
                });
                return;
            }
            g.dismiss(j.id);
            self.missing.remove(&j.id);
            ui.st.scroll(id("dl.history")).jump(0.);
        } else {
            g.retry(j.id, cx.settings);
        }
        self.asked.remove(&j.id);
        self.close_inspector(ui, cx);
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, j: &Job) {
        let th = cx.th;
        self.thumbs.poll(ui);
        self.check_results(r.y, r.h, r.y, ui.st.time);
        if self.visible && j.status == Status::Done {
            ui.wake_in(4.);
        }
        let gone = j.status == Status::Done && self.missing.contains(&j.id);
        let issue = gone || matches!(j.status, Status::Failed | Status::Stopped);
        if !issue && self.repair.is_some() {
            self.keyboard(ui, cx, false);
            self.repair = None;
        }
        let editing = self.repair.is_some();
        let back = rect(r.x, r.y, 28., 28.);
        let hit = circle_button(ui, th, id("dl.issue.back"), back, "\u{E72B}", 14.);
        ui.tip(&hit, back, &t("Back"));
        if hit.clicked || ui.take_key(vk::ESCAPE, false, false) {
            if editing {
                self.keyboard(ui, cx, false);
                self.repair = None;
            } else {
                self.close_inspector(ui, cx);
            }
            return;
        }
        let status = if editing {
            "Edit link"
        } else if gone {
            "File unavailable"
        } else {
            match j.status {
                Status::Done => "File preview",
                Status::Failed => "Download failed",
                Status::Stopped => "Stopped",
                Status::Waiting => "Waiting",
                Status::Running => "Downloading",
            }
        };
        ui.cv.text(
            &t(status),
            rect(r.x + 32., r.y, r.w * 0.55 - 32., 28.),
            &th.title(13.).middle().trim(),
        );
        ui.cv.text(
            &source(j),
            rect(r.x + r.w * 0.55, r.y, r.w * 0.45 - 4., 28.),
            &th.text_dim(11.).right().middle().trim(),
        );
        let foot = rect(r.x, r.bottom() - 32., r.w, 30.);
        let body = r.margin(3., 35., 3., 41.);
        let key = mix(id("dl.issue"), j.id);
        let mut submit = false;
        if let Some(value) = self.repair.as_mut() {
            ui.cv.text(
                title(j),
                rect(body.x, body.y + 9., body.w, 21.),
                &th.text(13.).semibold().middle().trim(),
            );
            let edit = field(
                ui,
                th,
                id("dl.repair"),
                rect(body.x, body.y + 38., body.w, 34.),
                value,
                &t("Paste a link or type a song"),
            );
            if edit.gained_focus {
                self.keyboard(ui, cx, true);
            }
            if !edit.focused && !edit.gained_focus {
                self.keyboard(ui, cx, false);
            }
            submit = edit.submitted;
            ui.cv.text(
                &t("The current format and download folder will be used."),
                rect(body.x, body.y + 78., body.w, 31.),
                &th.text_dim(11.).wrap().trim(),
            );
        } else {
            let pic = rect(body.x, body.cy() - 51., 107., 102.);
            self.artwork(ui, th, pic, j, gone, true);
            let (_, tint) = style(j.kind, th);
            let area = body.margin(121., 0., 0., 0.);
            let scroll = id("dl.issue.scroll");
            ui.scroll_begin(scroll, area);
            let w = area.w - 7.;
            let heading = th.text(14.).semibold().wrap();
            let height = ui.cv.measure(title(j), &heading, w).h.max(19.);
            let y = area.y + if issue { 11. } else { 16. };
            ui.cv
                .text(title(j), rect(area.x, y, w, height + 2.), &heading);
            let info = if gone {
                t("This file was moved or deleted. Download it again or change the link.")
            } else if j.status == Status::Stopped {
                t("Start a new download with the same link or edit it first.")
            } else {
                detail(j, cx.settings)
            };
            let style = if issue {
                th.text(11.5).color(th.c(rgb(0xFFAA93))).wrap()
            } else {
                th.text_dim(11.).wrap()
            };
            let h = ui.cv.measure(&info, &style, w).h.max(16.);
            let line = rect(area.x, y + height + 6., w, h + 2.);
            ui.cv.text(&info, line, &style);
            let bottom = line.bottom() + 9.;
            let mut content = bottom - area.y;
            if j.status == Status::Running {
                Self::track(ui, th, rect(area.x, bottom, w, 4.), j, tint);
                content += 12.;
            } else if j.status == Status::Done && !gone {
                ui.cv.text(
                    "\u{E8B7}",
                    rect(area.x, bottom, 15., 20.),
                    &TextStyle::icon(12., tint),
                );
                ui.cv.text(
                    folder(j),
                    rect(area.x + 21., bottom, w - 21., 20.),
                    &th.text(11.).middle().trim().color(tint),
                );
                content += 24.;
            }
            ui.scroll_end(scroll, area, content, &th.dim.a(0.45).into());
        }

        let primary = |ui: &mut Ui, label: &str| {
            capsule(
                ui,
                th,
                mix(key, id(label)),
                rect(foot.right() - 144., foot.y, 144., foot.h),
                &t(label),
                Tone::Accent,
            )
            .clicked
        };
        let secondary = |ui: &mut Ui, label: &str| {
            capsule(
                ui,
                th,
                mix(key, id(label)),
                rect(foot.x, foot.y, foot.w - 153., foot.h),
                &t(label),
                Tone::Plain,
            )
            .clicked
        };
        if issue {
            if editing {
                if secondary(ui, "Cancel") {
                    self.keyboard(ui, cx, false);
                    self.repair = None;
                } else if primary(ui, "Download") || submit {
                    self.retry(ui, cx, j, gone);
                }
            } else {
                let choose = versions(j);
                let edit = rect(
                    foot.x,
                    foot.y,
                    if choose {
                        (foot.w - 161.) / 2.
                    } else {
                        foot.w - 153.
                    },
                    foot.h,
                );
                if capsule(ui, th, mix(key, 4), edit, &t("Edit link"), Tone::Plain).clicked {
                    self.repair = Some(j.url.clone());
                    ui.set_focus(id("dl.repair"));
                    self.keyboard(ui, cx, true);
                }
                if choose
                    && capsule(
                        ui,
                        th,
                        mix(key, 5),
                        rect(edit.right() + 8., foot.y, edit.w, foot.h),
                        &t("Try again"),
                        Tone::Plain,
                    )
                    .clicked
                {
                    self.retry(ui, cx, j, gone);
                }
                if primary(ui, if choose { "Versions" } else { "Try again" }) {
                    if choose {
                        self.versions(ui, cx, j);
                    } else {
                        self.retry(ui, cx, j, gone);
                    }
                }
            }
        } else if j.status == Status::Done {
            if secondary(ui, "Show in folder") && self.grab.is_some() && !j.file.is_empty() {
                grab::open_result(Path::new(&j.file), true);
            }
            if primary(ui, if j.count > 0 { "Open folder" } else { "Open" })
                && self.grab.is_some()
                && !j.file.is_empty()
            {
                grab::open_result(Path::new(&j.file), false);
            }
        } else {
            if secondary(ui, "Stop") {
                if let Some(g) = &self.grab {
                    g.stop(j.id);
                }
            }
            if primary(ui, "Back to list") {
                self.close_inspector(ui, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_opens_only_the_failed_job_and_never_retries() {
        let mut p = DownloadsPage::sample();
        p.draft = "keep this draft".into();
        p.prefs = true;
        p.typing = true;
        p.repair = Some("existing repair".into());
        assert!(!p.show_download_issue(1));
        assert!(!p.show_download_issue(42));
        assert!(p.prefs && p.inspect.is_none());
        assert!(p.show_download_issue(3));
        assert!(p.focus_reset && !p.prefs && p.repair.is_none());
        assert_eq!(p.inspect, Some(3));
        assert_eq!(p.draft, "keep this draft");
        assert_eq!(p.snap.jobs[2].status, Status::Failed);
        p.snap.jobs[2].status = Status::Waiting;
        assert!(!p.show_download_issue(3));
    }

    #[test]
    fn file_previews_are_local_and_private() {
        let mut j = Job {
            url: "https://www.example.org/private?token=abc".into(),
            file: r"C:\Downloads\day.JPG".into(),
            ..Job::default()
        };
        assert_eq!(source(&j), "example.org");
        assert_eq!(folder(&j), "Downloads");
        assert_eq!(picture(&j, false), "");
        j.status = Status::Done;
        assert_eq!(picture(&j, false), j.file);
        assert_eq!(picture(&j, true), "");
        j.file = r"\\other-pc\share\photo.png".into();
        assert_eq!(picture(&j, false), "");
        j.file = r"C:\Downloads\movie.exe".into();
        assert_eq!(picture(&j, false), "");
    }

    #[test]
    fn preview_back_and_failure_editor_work_without_starting_downloads() {
        use pixo_ui::{pt, Gfx, Input, UiState, LEFT};
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 216, 1.).unwrap();
        let mut state = UiState::default();
        state.reduce_motion = true;
        let mut input = Input::default();
        input.mouse_in = true;
        let mut settings = Settings::default();
        let mut commands = Vec::new();
        let theme = pixo_kit::Theme::for_key("neon", 14);
        let mut time = 0.;
        let mut click = |page: &mut DownloadsPage, x: f32, y: f32| {
            for down in [false, true, false] {
                time += 0.025;
                input.mouse = pt(x, y);
                input.pressed[LEFT] = down && !input.down[LEFT];
                input.released[LEFT] = !down && input.down[LEFT];
                input.down[LEFT] = down;
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
                let mut cx = Cx {
                    th: &theme,
                    settings: &mut settings,
                    cmds: &mut commands,
                    menu: &mut Default::default(),
                    current: true,
                };
                page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
                surface.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
        };
        let mut page = DownloadsPage::sample();
        page.draft = "untouched".into();
        click(&mut page, 42., 179.);
        assert_eq!(page.inspect, Some(2));
        click(&mut page, 34., 18.);
        assert_eq!(page.inspect, None);
        assert!(page.show_download_issue(3));
        click(&mut page, 91., 194.);
        assert_eq!(page.repair.as_ref(), Some(&page.snap.jobs[2].url));
        click(&mut page, 91., 194.);
        assert!(page.repair.is_none());
        assert_eq!(page.draft, "untouched");
        assert_eq!(page.snap.jobs.len(), 3);
    }
}
