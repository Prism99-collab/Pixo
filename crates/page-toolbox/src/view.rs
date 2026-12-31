use super::*;
use pixo_core::loc::t;
use pixo_kit::{capsule, circle_button, fill_shape, row_button, stroke_shape, Tone};
use pixo_ui::{id, mix, rect, Fit, Paint, Response, TextStyle};
fn dragging(resp: &Response) -> bool {
    resp.held && resp.drag_total.x.hypot(resp.drag_total.y) > 5.
}
pub(super) fn kind_label(k: Kind, n: usize) -> &'static str {
    match k {
        Kind::Image => "Picture",
        Kind::Video => "Video",
        Kind::Audio => "Sound",
        Kind::Pdf => "PDF",
        Kind::Text => "Text",
        Kind::Zip => "Zip",
        Kind::Other if n > 1 => "Mixed files",
        _ => "File",
    }
}
// The same four accents identify file families in the picker and action grid.
fn tint(th: &pixo_kit::Theme, kind: Kind) -> pixo_ui::Color {
    use pixo_kit::sys;
    let hue = match kind {
        Kind::Image => sys::TEAL,
        Kind::Pdf => sys::PINK,
        Kind::Video => sys::PURPLE,
        Kind::Audio => sys::ORANGE,
        _ => return th.accent,
    };
    th.c(hue).mix(th.ink, 0.22)
}

fn file_stack(ui: &mut Ui, th: &pixo_kit::Theme, box_: Rect) {
    let center = box_.center();
    let k = (box_.h / 82.).min(1.);
    let hovered = ui.contains_mouse(box_);
    let fan = if ui.st.reduce_motion { 0. } else {
        ui.spring_fine_from(id("tb.fan"), 0., hovered as u8 as f32, 0.26, 0.9)
    };
    ui.push_zoom(k, center);
    for (dx, dy, kind, glyph) in [
        (12., -10., Kind::Video, "\u{E714}"),
        (-13., -4., Kind::Pdf, "\u{EA90}"),
        (0., 9., Kind::Image, "\u{EB9F}"),
    ] {
        let color = tint(th, kind);
        let r = rect(center.x + dx - 22., center.y + dy - 25. - fan * if dx == 0. { 4. } else { 1. }, 44., 50.);
        if fan > 0. { ui.cv.push_rotate(dx * 0.85 * fan, pixo_ui::pt(center.x, center.y + 22.)); }
        fill_shape(ui, th, r, th.radius(9.), th.top);
        fill_shape(
            ui,
            th,
            r,
            th.radius(9.),
            Paint::diagonal(&[
                pixo_ui::stop(0., color.a(0.54)),
                pixo_ui::stop(1., color.a(0.12)),
            ]),
        );
        stroke_shape(ui, th, r.inset(0.5), th.radius(9.), color.a(0.75), 1.);
        ui.cv
            .text(glyph, r, &TextStyle::icon(19., color.mix(th.ink, 0.48)));
        if fan > 0. { ui.cv.pop(); }
    }
    ui.pop();
}

impl ToolboxPage {
    pub(super) fn confirm_ffmpeg(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let Some((act, option)) = self.pending_ffmpeg.as_ref() else { return };
        let th = cx.th;
        let name = self.item.as_ref().map_or("", |item| &item.name);
        let context = match option {
            Some(value) => format!("{} · {} · {name}", t(act.label), t(value)),
            None => format!("{} · {name}", t(act.label)),
        };
        let top = r.cy() - 68.;
        let line = |y, h| rect(r.x + 4., top + y, r.w - 8., h);
        ui.cv.text(&context, line(0., 17.), &th.text_dim(11.).center().middle().trim());
        ui.cv.text(&t("Download and run FFmpeg?"), line(20., 24.), &th.title(16.).center().middle().trim());
        ui.cv.text(
            &t("This action needs a one-time download from GitHub (about 100 MB). Pixo checks the download before use. Your files stay local."),
            line(47., 49.),
            &th.text(11.5).center().wrap().line_height(15.),
        );
        let width = ((r.w - 10.) * 0.5).min(154.);
        let y = top + 105.;
        let cancel = capsule(ui, th, id("tb.ffmpeg.cancel"), rect(r.cx() - width - 5., y, width, 29.), &t("Cancel"), Tone::Plain);
        let accept = capsule(ui, th, id("tb.ffmpeg.download"), rect(r.cx() + 5., y, width, 29.), &t("Download and run"), Tone::Accent);
        ui.tip(&accept, rect(r.cx() + 5., y, width, 29.), "github.com/yt-dlp/FFmpeg-Builds");
        if cancel.clicked {
            self.pending_ffmpeg = None;
        } else if accept.clicked {
            if let Some((act, option)) = self.pending_ffmpeg.take() {
                self.run(act, option, cx.settings, true);
            }
        }
    }

    pub(super) fn empty(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let recent = cx.settings.toolbox_show_recent && !self.recent.is_empty();
        let card = rect(r.x, r.y, r.w, if recent { 91. } else { r.h - 63. });
        // Feather the backdrop into the page, including on angular themes.
        let shade = pixo_ui::Color::BLACK;
        ui.cv.fill_oval(card, Paint::glow(shade.a(0.16)));
        let icon = rect(card.x + 8., card.cy() - 40., 90., 80.);
        file_stack(ui, th, icon);
        let left = icon.right() + 8.;
        ui.cv.text(
            &t("Drop files here"),
            rect(left, card.cy() - 39., card.right() - left - 34., 23.),
            &th.title(16.).middle().trim(),
        );
        ui.cv.text(
            &t("Convert, compress or edit on this PC"),
            rect(left, card.cy() - 15., card.right() - left - 10., 17.),
            &th.text_dim(11.).middle().trim(),
        );
        let pick = rect(left, card.cy() + 10., 114., 28.);
        ui.push_disabled(self.rx.is_some() || self.sample);
        let choose = capsule(ui, th, id("tb.pick"), pick, &t("Pick files"), Tone::Accent);
        ui.tip(&choose, pick, "Ctrl+O");
        if choose.clicked {
            self.choose(cx, Kind::Other);
        }
        let paste = rect(
            pick.right() + 8.,
            pick.y,
            card.right() - pick.right() - 21.,
            pick.h,
        );
        let offered = if cx.settings.toolbox_offer_copied && !self.sample {
            windows_io::available()
        } else {
            None
        };
        if let Some(action) = offered {
            let resp = capsule(ui, th, id("tb.paste"), paste, &t(action), Tone::Plain);
            ui.tip(&resp, paste, "Ctrl+V");
            if resp.clicked {
                self.load(windows_io::paste);
            }
        } else {
            ui.cv.text(
                &t("Ctrl+O  ·  Browse"),
                paste,
                &th.text_dim(10.5).center().middle().trim(),
            );
        }
        if !recent {
            let width = (r.w - 18.) / 4.;
            ui.cv.fill_oval(
                rect(r.x, card.bottom() + 7., r.w, 56.),
                Paint::glow(shade.a(0.13)),
            );
            for (i, (kind, label, glyph, formats)) in [
                (Kind::Image, "Images", "\u{EB9F}", "PNG · JPG"),
                (Kind::Pdf, "PDF", "\u{EA90}", "Merge · Split"),
                (Kind::Video, "Video", "\u{E714}", "MP4 · GIF"),
                (Kind::Audio, "Audio", "\u{E8D6}", "MP3 · WAV"),
            ]
            .into_iter()
            .enumerate()
            {
                let tile = rect(
                    r.x + i as f32 * (width + 6.),
                    card.bottom() + 7.,
                    width,
                    56.,
                );
                let key = mix(id("tb.family"), i as u64);
                let resp = ui.interact(key, tile);
                let hot = ui.feedback(mix(key, 9), &resp, 0.78);
                if resp.hovered {
                    ui.cursor(pixo_ui::Cursor::Hand);
                }
                let color = tint(th, kind);
                if hot > 0. {
                    ui.cv.fill_oval(tile, Paint::glow(color.a(hot * 0.20)));
                }
                let label = t(label);
                let style = th.title(11.).middle().trim();
                let text_w = ui.cv.measure(&label, &style, f32::INFINITY).w.ceil().min(width - 26.);
                let x = tile.cx() - (text_w + 22.) / 2.;
                let y = tile.y + 7. - hot * 1.5 + if resp.held { 1.5 } else { 0. };
                ui.cv.text(
                    glyph,
                    rect(x, y, 18., 20.),
                    &TextStyle::icon(13., color.mix(th.ink, hot * 0.22)),
                );
                ui.cv.text(&label, rect(x + 22., y, text_w, 20.), &style);
                ui.cv.text(
                    &t(formats),
                    rect(tile.x + 3., tile.y + 28., width - 6., 19.),
                    &th.text_dim(10.).middle().center().trim(),
                );
                if resp.clicked {
                    self.choose(cx, kind);
                }
            }
        }
        ui.pop();
        if !recent {
            return;
        }
        let h = rect(r.x + 6., card.bottom() + 4., r.w - 12., 23.);
        ui.cv.text(&t("Made lately"), h, &th.text_dim(11.).middle());
        if capsule(
            ui,
            th,
            id("tb.forget"),
            rect(h.right() - 74., h.y, 74., 22.),
            &t("Forget"),
            Tone::Plain,
        )
        .clicked
        {
            self.recent.clear();
            self.save_recent(cx.settings);
            return;
        }
        let list = rect(
            r.x,
            h.bottom() + 2.,
            r.w,
            (r.bottom() - h.bottom() - 2.).max(20.),
        );
        let sc = id("tb.recent");
        ui.scroll_begin(sc, list);
        for (i, f) in self.recent.iter().enumerate() {
            let row = rect(list.x, list.y + i as f32 * 23., list.w - 6., 22.);
            let resp = row_button(ui, th, mix(sc, 1 + i as u64), row);
            let path = Path::new(&f.path);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            ui.cv.text(
                &name,
                rect(row.x + 6., row.y, 202., row.h),
                &th.text(11.).middle().trim(),
            );
            ui.cv.text(
                &f.note,
                rect(row.x + 214., row.y, 176., row.h),
                &th.text_dim(10.5).right().middle().trim(),
            );
            ui.tip(&resp, row, &f.path);
            if dragging(&resp) && !self.drag {
                self.drag = true;
                cx.cmds.push(Cmd::DragFiles(vec![path.to_path_buf()]));
            } else if resp.clicked && !self.drag {
                windows_io::launch(path, false)
            } else if resp.right_clicked {
                windows_io::launch(path, true)
            }
        }
        ui.scroll_end(
            sc,
            list,
            self.recent.len() as f32 * 23.,
            &Paint::from(th.faint),
        );
    }
    pub(super) fn loaded(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let Some(item) = self.item.as_mut() else {
            return;
        };
        let color = tint(th, item.kind);
        let panel = rect(r.x, r.y + 2., 120., r.h - 4.);
        fill_shape(ui, th, panel, th.radius(12.), th.surface(0.11));
        pixo_kit::faded_surface(ui, panel, color, 0.055, false);
        let thumb = rect(panel.x + 6., panel.y + 6., panel.w - 12., panel.h - 82.);
        fill_shape(ui, th, thumb, th.radius(9.), color.a(0.09));
        if let Some(p) = item.preview.as_ref().filter(|_| self.image.is_none()) {
            self.image = ui.cv.g.image_from_bgra(p.width, p.height, &p.bgra);
        }
        if let Some(image) = &self.image {
            ui.cv.image(image, thumb, th.radius(12.), 1., Fit::Contain);
        } else if let Some(text) = &item.source.text {
            let short = text.chars().take(260).collect::<String>();
            ui.cv.text(
                &short,
                thumb.margin(9., 9., 9., 6.),
                &th.text_dim(10.5).wrap().line_height(14.).trim(),
            );
        } else {
            let glyph = match item.kind {
                Kind::Video => "\u{E714}",
                Kind::Audio => "\u{E8D6}",
                Kind::Image => "\u{EB9F}",
                Kind::Pdf => "\u{EA90}",
                Kind::Zip => "\u{E7B8}",
                _ => "\u{E8A5}",
            };
            ui.cv.text(glyph, thumb, &TextStyle::icon(29., color));
        }
        if item.source.files.len() > 1 {
            let badge = rect(thumb.right() - 43., thumb.bottom() - 24., 38., 19.);
            fill_shape(ui, th, badge, th.radius(8.), th.top);
            ui.cv.text(
                &format!("+{}", item.source.files.len() - 1),
                badge,
                &th.text(11.).center().middle(),
            );
        }
        let x = rect(thumb.right() - 26., thumb.y + 4., 22., 22.);
        fill_shape(ui, th, x, th.radius(11.), th.top);
        let close = circle_button(ui, th, id("tb.again"), x, "\u{E711}", 9.);
        ui.tip(&close, x, &t("Start again"));
        if close.clicked {
            self.reset();
            self.image = None;
            self.item = None;
            return;
        }
        let name = rect(thumb.x + 1., thumb.bottom() + 5., thumb.w - 2., 17.);
        ui.cv
            .text(&item.name, name, &th.title(11.5).center().middle().trim());
        ui.cv.text(
            &item.meta,
            rect(name.x, name.bottom(), name.w, 15.),
            &th.text_dim(10.5).center().middle().trim(),
        );
        let hint = ui.interact(id("tb.name"), name);
        ui.tip(&hint, name, &item.name);
        let next = self.done.as_ref().is_some_and(|d| !d.files.is_empty());
        let action = rect(thumb.x, panel.bottom() - 32., thumb.w, 25.);
        ui.push_disabled(self.rx.is_some() || self.sample);
        let change = capsule(
            ui,
            th,
            id("tb.replace"),
            action,
            &t(if next { "Use result" } else { "Change file" }),
            if next { Tone::Accent } else { Tone::Plain },
        );
        ui.pop();
        if change.clicked {
            if let Some(done) = self.done.as_ref().filter(|_| next) {
                let files = done.files.clone();
                self.load(move || {
                    Ok(Some(Selection {
                        files,
                        ..Default::default()
                    }))
                });
            } else {
                self.choose(cx, Kind::Other);
            }
            return;
        }
        let head = rect(r.x + 132., r.y, r.w - 132., 24.);
        let mut pick = None;
        let mut back = false;
        let choices = self.choice.as_ref();
        if let Some(a) = choices {
            back = row_button(ui, th, id("tb.back"), head).clicked;
            ui.cv.text(
                &format!("‹   {}", t(a.label)),
                head,
                &th.title(12.).middle().trim(),
            );
        } else {
            let name = t(kind_label(item.kind, item.source.files.len()));
            ui.cv.text(
                &format!("{}  ·  {}", name, t("Tools")),
                head.margin(2., 0., 38., 0.),
                &th.title(12.5).middle().trim(),
            );
        }
        let area = rect(head.x, head.bottom() + 4., head.w, r.h - 28.);
        let count = choices.map_or(item.acts.len(), |a| a.options.len());
        if count == 0 {
            ui.cv.text(
                &t("Nothing to do with this one yet"),
                area,
                &th.text_dim(11.).wrap(),
            );
        }
        let sc = id(if choices.is_some() {
            "tb.options"
        } else {
            "tb.actions"
        });
        if self.reset_scroll {
            ui.st.scroll(id("tb.actions")).jump(0.);
            ui.st.scroll(id("tb.options")).jump(0.);
            self.reset_scroll = false;
        }
        ui.scroll_begin(sc, area);
        ui.push_disabled(self.rx.is_some() || self.sample);
        let stride = ((area.h - 2.) / count.div_ceil(2).clamp(3, 5) as f32).clamp(31., 44.);
        for i in 0..count {
            let act = choices.unwrap_or_else(|| &item.acts[i]);
            let option = choices.map(|a| a.options[i]);
            let more = option.is_none() && !act.options.is_empty();
            let label = t(option.unwrap_or(act.label));
            let w = (area.w - 12.) / 2.;
            let tile = rect(
                area.x + ((i % 2) as f32) * (w + 6.),
                area.y + 1. + (i / 2) as f32 * stride,
                w,
                stride - 5.,
            );
            let key = mix(sc, i as u64 + 1);
            let resp = ui.interact(key, tile);
            if resp.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            let hot = ui.feedback(mix(key, 31), &resp, 0.78);
            let zoom = pixo_kit::press_scale(ui, key, resp.held || resp.pressed, 0.96);
            let accent = match act.key {
                "jpg" | "png" | "webp" | "ico" | "tiff" | "gif" | "pages" => tint(th, Kind::Image),
                "mp3" | "wav" | "flac" | "even" => tint(th, Kind::Audio),
                "pdf" | "merge" | "split" | "protate" | "ptext" => tint(th, Kind::Pdf),
                "mp4" | "vsmall" | "resize" | "case" | "b64" => tint(th, Kind::Video),
                _ => th.accent,
            };
            ui.push_zoom(zoom, tile.center());
            pixo_kit::faded_surface(ui, tile, accent, 0.055 + hot * 0.15, resp.held);
            let side = if option.is_none() { 31. } else { 10. };
            if option.is_none() {
                let icon = rect(tile.x + 5., tile.cy() - 10., 20., 20.);
                ui.cv.text(act.glyph, icon, &TextStyle::icon(11., accent));
            }
            if more {
                ui.cv.text(
                    "›",
                    rect(tile.right() - 14., tile.y, 12., tile.h),
                    &th.text_dim(13.).middle(),
                );
            }
            let words = tile.margin(side, 0., if more { 16. } else { 8. }, 0.);
            ui.cv.text(
                &label,
                words,
                &th.text(if label.chars().count() > 15 { 10. } else { 11. })
                    .middle()
                    .trim(),
            );
            ui.pop();
            ui.tip(&resp, tile, &label);
            if resp.clicked {
                pick = Some((act.clone(), option, more));
            }
        }
        ui.pop();
        ui.scroll_end(
            sc,
            area,
            count.div_ceil(2) as f32 * stride,
            &Paint::from(th.faint),
        );
        if back {
            self.choice = None;
        }
        if let Some((act, option, more)) = pick {
            pixo_sound::play("Tap");
            if more {
                self.choice = Some(act);
                ui.st.scroll(id("tb.options")).jump(0.);
            } else {
                self.run(act, option, cx.settings, false);
            }
        }
    }
    pub(super) fn bar(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        fill_shape(ui, th, r, th.radius(10.), th.tile_flat);
        let mut x = r.right() - 4.;
        let mut button = |ui: &mut Ui, k: &str, label: &str| {
            x -= 59.;
            capsule(
                ui,
                th,
                id(k),
                rect(x, r.y + 4., 55., 24.),
                &t(label),
                Tone::Plain,
            )
            .clicked
        };
        let mut text = self.error.as_deref().map(t).unwrap_or_default();
        if self.rx.is_some() {
            let fraction = self
                .progress
                .fetching
                .as_ref()
                .and_then(|p| p.total.filter(|&n| n > 0).map(|n| p.done as f64 / n as f64))
                .or(self.progress.fraction);
            text = if self.progress.fetching.is_some() {
                t("Downloading media tools…")
            } else {
                t(&self.label)
            };
            if let Some(f) = fraction {
                text.push_str(&format!("  {:.0}%", f * 100.));
                pixo_kit::motion::transfer(ui, id("tb.work"), rect(r.x+10., r.bottom()-2., r.w-20., 2.), f as f32, th.accent);
            } else if !ui.st.reduce_motion {
                let p = ((ui.st.time * 2.).sin() as f32 + 1.) * 0.5;
                ui.cv.fill_rect(
                    rect(r.x + 10. + p * (r.w - 95.), r.bottom() - 2., 75., 2.),
                    th.accent,
                );
                ui.animate();
            }
            if !self.dialog && button(ui, "tb.stop", "Stop") {
                self.cancel.store(true, Ordering::Release);
            }
            if self.cancel.load(Ordering::Acquire) {
                text = t("Stopping…");
            }
        } else if let Some(done) = &mut self.done {
            if let Some(value) = done.copy.as_ref() {
                if button(ui, "tb.copy", "Copy") && pixo_ui::win::set_clipboard_text(value) {
                    done.copy = None;
                    done.note = t("Copied");
                }
            } else if let Some(first) = done.files.first() {
                if button(ui, "tb.show", "Show") {
                    windows_io::launch(first, true);
                }
                if done.files.len() == 1 && button(ui, "tb.open", "Open") {
                    windows_io::launch(first, false);
                }
            }
            text = done.note.clone();
        }
        let msg = rect(r.x + 11., r.y, x - r.x - 14., r.h);
        let resp = ui.interact(id("tb.result"), msg);
        let color = if self.error.is_some() {
            th.c(pixo_kit::sys::RED)
        } else {
            th.ink
        };
        ui.cv
            .text(&text, msg, &th.text(11.).middle().trim().color(color));
        ui.tip(&resp, msg, &text);
        if dragging(&resp) && !self.drag {
            if let Some(done) = self.done.as_ref().filter(|d| !d.files.is_empty()) {
                self.drag = true;
                cx.cmds.push(Cmd::DragFiles(done.files.clone()));
            }
        }
    }
}
