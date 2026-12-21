use super::*;
use pixo_core::loc::t;
use pixo_kit::{capsule, segment, switch_row, Tone};
use pixo_ui::{id, mix, rect};

impl ToolboxPage {
    pub(super) fn options(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, tab: usize) {
        let th = cx.th;
        let s = &mut *cx.settings;
        let mut changed = false;
        let head = rect(r.x, r.y, 70., 27.);
        if capsule(ui, th, id("tb.done"), head, &t("Done"), Tone::Plain).clicked
            || ui.take_key(27, false, false)
        {
            self.tab = None;
            return;
        }
        if let Some(to) = pixo_kit::tab_segment(
            ui,
            th,
            id("tb.tabs"),
            rect(head.right() + 10., r.y, r.w - 80., 27.),
            &[&t("Results"), &t("Quality"), &t("History")],
            tab,
        ) {
            self.tab = Some(to);
        }
        let row = |i: usize| rect(r.x + 4., r.y + 37. + i as f32 * 33., r.w - 8., 30.);
        let choose = |ui: &mut Ui, n: usize, title: &str, labels: &[&str], current: usize| {
            let a = row(n);
            ui.cv.text(
                &t(title),
                rect(a.x, a.y, 99., a.h),
                &th.text(11.5).middle().trim(),
            );
            let track = rect(a.x + 102., a.y + 2., a.w - 102., 26.);
            segment(
                ui,
                th,
                mix(id("tb.choice"), (tab * 5 + n) as u64),
                track,
                labels,
                current,
            )
        };
        match tab {
            0 => {
                let dest = ["beside", "downloads", "folder"];
                let current = dest
                    .iter()
                    .position(|k| s.toolbox_save_to == *k)
                    .unwrap_or(0);
                let choice = choose(
                    ui,
                    0,
                    "Save to",
                    &[&t("Beside file"), &t("Downloads"), &t("Folder")],
                    current,
                );
                let mut folder = choice == Some(2);
                if let Some(i @ 0..=1) = choice {
                    s.toolbox_save_to = dest[i].into();
                    changed = true;
                }
                let a = row(1);
                if s.toolbox_save_to == "folder" {
                    ui.cv.text(
                        &s.toolbox_folder,
                        rect(a.x, a.y, a.w - 146., a.h),
                        &th.text_dim(11.).middle().trim(),
                    );
                    folder |= capsule(
                        ui,
                        th,
                        id("tb.folder"),
                        rect(a.right() - 142., a.y, 72., 26.),
                        &t("Change"),
                        Tone::Plain,
                    )
                    .clicked;
                    if capsule(
                        ui,
                        th,
                        id("tb.open.folder"),
                        rect(a.right() - 66., a.y, 66., 26.),
                        &t("Open"),
                        Tone::Plain,
                    )
                    .clicked
                        && !self.sample
                    {
                        windows_io::launch(Path::new(&s.toolbox_folder), false);
                    }
                } else {
                    ui.cv.text(
                        &t("The original is never changed"),
                        a,
                        &th.text_dim(11.).middle().trim(),
                    );
                }
                if folder && self.rx.is_none() && !self.sample {
                    self.dialog = true;
                    cx.cmds.push(Cmd::HoldOpen(true));
                    let (tx, rx) = mpsc::channel();
                    self.rx = Some(rx);
                    let wake = self.wake.clone();
                    std::thread::spawn(move || {
                        pixo_ui::win::init_com();
                        let _ = tx.send(Reply::Folder(windows_io::folder()));
                        wake();
                    });
                }
                let after = ["nothing", "open", "folder"];
                let current = after.iter().position(|k| s.toolbox_then == *k).unwrap_or(0);
                if let Some(i) = choose(
                    ui,
                    2,
                    "Then",
                    &[&t("Nothing"), &t("Open"), &t("Show folder")],
                    current,
                ) {
                    s.toolbox_then = after[i].into();
                    changed = true;
                }
                if switch_row(
                    ui,
                    th,
                    id("tb.auto_copy"),
                    row(3),
                    &t("Text results go on the clipboard"),
                    "",
                    s.toolbox_copy_text,
                ) {
                    s.toolbox_copy_text = !s.toolbox_copy_text;
                    changed = true;
                }
            }
            1 => {
                let levels = ["small", "balanced", "best"];
                for (n, (label, v)) in [
                    ("Pictures", &mut s.toolbox_picture_quality),
                    ("Videos", &mut s.toolbox_video_quality),
                ]
                .into_iter()
                .enumerate()
                {
                    if let Some(i) = choose(
                        ui,
                        n,
                        label,
                        &[&t("Lighter"), &t("Balanced"), &t("Best")],
                        tb::level_of(v) as usize,
                    ) {
                        *v = levels[i].into();
                        changed = true;
                    }
                }
                for (n, (label, v, choices, unit)) in [
                    (
                        "GIF length",
                        &mut s.toolbox_gif_seconds,
                        &[5, 10, 20, 30][..],
                        "s",
                    ),
                    (
                        "GIF frames",
                        &mut s.toolbox_gif_fps,
                        &[10, 15, 24][..],
                        "fps",
                    ),
                    (
                        "GIF width",
                        &mut s.toolbox_gif_width,
                        &[320, 480, 720][..],
                        "px",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let labels: Vec<_> = choices.iter().map(|a| format!("{a} {unit}")).collect();
                    let current = choices.iter().position(|a| *a == *v).unwrap_or(1);
                    if let Some(i) = choose(
                        ui,
                        n + 2,
                        label,
                        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
                        current,
                    ) {
                        *v = choices[i];
                        changed = true;
                    }
                }
            }
            _ => {
                for (i, (label, on)) in [
                    ("Offer what you copied", &mut s.toolbox_offer_copied),
                    ("In the drop zone", &mut s.toolbox_in_drop),
                    ("Show what I made lately", &mut s.toolbox_show_recent),
                    ("Keep the list when Pixo restarts", &mut s.toolbox_keep),
                ]
                .into_iter()
                .enumerate()
                {
                    if switch_row(
                        ui,
                        th,
                        mix(id("tb.history"), i as u64),
                        row(i),
                        &t(label),
                        "",
                        *on,
                    ) {
                        *on = !*on;
                        changed = true;
                    }
                }
                if capsule(
                    ui,
                    th,
                    id("tb.clear_recent"),
                    row(4),
                    &t("Forget recent results"),
                    Tone::Plain,
                )
                .clicked
                {
                    self.recent.clear();
                    changed = true;
                }
            }
        }
        if changed && !self.sample {
            s.toolbox_recent = tb::recent_to_settings(&self.recent, s.toolbox_keep);
            cx.cmds.push(Cmd::SettingsChanged);
            pixo_sound::play("Pick");
        }
    }
}
