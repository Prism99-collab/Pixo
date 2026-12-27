use crate::{
    icons::Icons,
    layout::{Arrangement, Bounds, Layout, MAX_DESKS, MAX_WINDOWS},
    shelf::{region, VISIBLE},
    state::{DesksPage, Screen},
};
use pixo_core::{loc::tr, settings::Settings};
use pixo_kit::{
    capsule, circle_button, field, press_scale, row_button, sys, Cmd, Cx, Page, Theme, Tone,
};
use pixo_ui::{id, mix, rect, stop, vk, Color, Paint, Rect, Ui};

fn glyph(ui: &mut Ui, th: &Theme, r: Rect, g: &str, hint: &str, key: &str) -> bool {
    let b = circle_button(ui, th, id(key), r, g, 14.);
    ui.tip(&b, r, tr(hint));
    b.clicked
}

fn preview(ui: &mut Ui, th: &Theme, icons: &mut Icons, r: Rect, layout: &Layout, accent: Color) {
    let displays = layout.screens();
    let w = (r.w - 3. * (displays.len() - 1) as f32) / displays.len() as f32;
    if w < 4. {
        return;
    }
    for (i, display) in displays.iter().enumerate() {
        let area = rect(r.x + i as f32 * (w + 3.), r.y, w, r.h);
        ui.cv.fill_rrect(area, 6., th.ink.a(0.05));
        ui.push_clip_rrect(area, 6.);
        for (j, s) in layout
            .slots
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, s)| s.screen == *display)
        {
            let b = if s.maximized {
                Bounds::FULL
            } else {
                s.bounds.fitted()
            };
            let tile = rect(
                area.x + b.x * area.w,
                area.y + b.y * area.h,
                area.w * b.w,
                area.h * b.h,
            )
            .inset(1.);
            if tile.w < 2. || tile.h < 2. {
                continue;
            }
            let radius = 4_f32.min(tile.h * 0.4).min(tile.w * 0.4);
            let c = match j % 3 {
                1 => th.c(sys::TEAL),
                2 => th.c(sys::ORANGE),
                _ => accent,
            };
            ui.cv.fill_rrect(
                tile,
                radius,
                Paint::vertical(&[stop(0., c.a(0.35)), stop(1., c.a(0.12))]),
            );
            ui.cv.stroke_rrect(tile, radius, c.a(0.38), 0.8);
            let d = 21_f32.min(tile.w - 4.).min(tile.h - 4.);
            if d >= 10. {
                icons.draw(ui, th, &s.path, s.live, tile.place(d, d, 0.5, 0.5));
            }
        }
        ui.pop();
    }
}

fn template(ui: &mut Ui, area: Rect, mode: Arrangement, color: Color, hover: f32) {
    let area = area.inset(7.);
    let count = if mode == Arrangement::Grid { 4 } else { 3 };
    for i in 0..count {
        let b = if mode == Arrangement::Current {
            Bounds {
                x: i as f32 * 0.18,
                y: i as f32 * 0.16,
                w: 0.64,
                h: 0.68,
            }
        } else {
            mode.placement(i, count)
        };
        let tile = rect(
            area.x + b.x * area.w,
            area.y + b.y * area.h,
            area.w * b.w,
            area.h * b.h,
        )
        .inset(1.5);
        let alpha = if i == 0 { 0.28 } else { 0.13 };
        ui.cv.fill_rrect(tile, 4., color.a(alpha + hover * 0.1));
        ui.cv.stroke_rrect(tile, 4., color.a(0.6), 0.9);
    }
}

impl DesksPage {
    fn dashboard(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let b = r.inset_xy(18., 0.);
        let at = |x, y, w, h| rect(b.x + x, b.y + y, w, h);
        let saved = self.book.iter().flatten().count();
        let max = saved.saturating_sub(VISIBLE);
        let empty = saved == 0;
        let available = self.book.iter().position(Option::is_none);
        let enabled = cx.current && !cx.menu.is_open() && !self.busy() && !self.demo;
        let strip = region(r);
        let mut add = None;

        self.display_picker(ui, cx, at(0., 1., 140., 28.));
        if !empty {
            ui.cv.text(
                &format!("{saved} / {MAX_DESKS}"),
                at(150., 0., 59., 30.),
                &th.number(11.).color(th.dim).middle(),
            );
        }
        let show_add = saved >= VISIBLE && available.is_some();
        let tools_end = b.w - if show_add { 39. } else { 0. };
        let icons_end = tools_end - if self.can_undo() { 68. } else { 0. };
        if glyph(
            ui,
            th,
            at(icons_end - if empty { 28. } else { 62. }, 1., 28., 27.),
            "\u{E765}",
            "Desks shortcuts",
            "desks.keys",
        ) {
            cx.cmds.push(Cmd::OpenPrefs("Shortcuts".into()));
        }
        if !empty
            && glyph(
                ui,
                th,
                at(icons_end - 28., 1., 28., 27.),
                "\u{E72C}",
                "Refresh open windows",
                "desks.refresh",
            )
        {
            self.refresh();
            cx.cmds.push(Cmd::WantKeyboard(true));
        }
        if self.can_undo()
            && capsule(
                ui,
                th,
                id("desks.undo"),
                at(tools_end - 60., 1., 60., 27.),
                tr("Undo"),
                Tone::Plain,
            )
            .clicked
        {
            self.revert();
        }
        if show_add {
            let button = at(b.w - 30., 1., 30., 27.);
            ui.cv.fill_rrect(button, 8., th.accent.a(0.19));
            let hit = circle_button(ui, th, id("desks.add"), button, "\u{E710}", 15.);
            ui.tip(&hit, button, tr("New layout"));
            if hit.clicked {
                add = Some(Arrangement::Current);
            }
        }

        let previous = self.shelf.start;
        if max > 0 {
            if enabled {
                self.shelf.scroll(ui, strip, max);
            }
            for (forward, x, g, tip, key) in [
                (false, b.w - 63., "\u{E76B}", "Previous", "desks.prev"),
                (true, b.w - 29., "\u{E76C}", "Next", "desks.next"),
            ] {
                let disabled = if forward {
                    self.shelf.start >= max
                } else {
                    self.shelf.start == 0
                };
                ui.push_disabled(disabled);
                ui.push_alpha(if disabled { 0.3 } else { 1. });
                if glyph(ui, th, at(x, 181., 29., 27.), g, tip, key) {
                    self.shelf.move_by(if forward { 1 } else { -1 }, max);
                }
                ui.pop();
                ui.pop();
            }
        }

        let gap = 8.;
        let stride = (b.w + gap) / VISIBLE as f32;
        let w = stride - gap;
        let pos = self.shelf.offset(ui, stride, max, enabled);
        let rail = at(0., 165., b.w, 14.);
        ui.cv.fill_rrect(rail.inset_xy(0., 6.), 1., th.ink.a(0.12));
        if max > 0 {
            let thumb = self.shelf.scrub(ui, rail, max, pos);
            ui.cv.fill_rrect(thumb, 1.5, th.accent.mix(th.ink, 0.22));
        }
        if self.shelf.start != previous {
            self.refresh_if_stale();
        }
        let mut action = None;
        ui.push_clip(strip);
        // Render only the four cards in view, plus the entering edge in transit.
        let cards = if empty { Arrangement::ALL.len() } else { saved };
        let count = cards + usize::from(cards < VISIBLE);
        let mut items = self.book.iter().enumerate().filter(|(_, d)| d.is_some());
        for col in 0..count {
            let item = if !empty && col < saved {
                items.next()
            } else {
                None
            };
            let tile = at((col as f32 - pos) * stride, 37., w, 95.);
            if !ui.visible(tile) {
                continue;
            }
            let idx = item.map_or(MAX_DESKS + col, |(i, _)| i);
            let key = mix(id("desks.tile"), idx as u64);
            let hit_area = if item.is_some() {
                tile
            } else {
                rect(tile.x, tile.y, tile.w, 122.)
            };
            let hit = row_button(ui, th, key, hit_area);
            if hit.pressed && max > 0 {
                self.shelf.begin_drag(ui, pos);
            }
            let dragging = self.shelf.dragging;
            let k = press_scale(ui, key, !dragging && (hit.held || hit.pressed), 0.968);
            let hover = ui.fade(mix(key, 47), !dragging && hit.hovered, 0.12);
            let colors = [
                sys::BLUE,
                sys::PURPLE,
                sys::ORANGE,
                sys::TEAL,
                sys::PINK,
                sys::CYAN,
            ];
            let tint = if col == cards {
                th.accent
            } else {
                th.c(colors[item.map_or(col, |(i, _)| i) % colors.len()])
            };
            let accent = tint.mix(th.ink, 0.18);
            let preview_area = rect(tile.x, tile.y, tile.w, 67.);
            ui.push_zoom(k, tile.center());
            ui.cv.fill_rrect(
                preview_area,
                9.,
                Paint::vertical(&[
                    stop(0., accent.a(0.13 + hover * 0.10)),
                    stop(1., accent.a(0.045 + hover * 0.06)),
                ]),
            );
            ui.cv.stroke_rrect(
                preview_area.inset(0.5),
                8.5,
                accent.a(0.28 + 0.42 * hover),
                1.,
            );
            let caption = rect(tile.x + 1., tile.y + 70., tile.w - 2., 24.);
            let row = rect(tile.x, tile.bottom(), tile.w, 27.);
            if let Some((i, Some(d))) = item {
                preview(ui, th, &mut self.icons, preview_area.inset(4.), d, accent);
                ui.cv.text(&d.name, caption, &th.title(12.).middle().trim());
                if hit.hovered && !dragging {
                    let mut tip = format!("{} {}", tr("Restore"), d.name);
                    if i < 9 {
                        tip.push_str(&format!("  ·  Ctrl+{}", i + 1));
                    }
                    if self.counts.as_ref().is_some_and(|c| c[i].ambiguous) {
                        tip.push_str("  ·  ");
                        tip.push_str(tr("Duplicate windows may be skipped"));
                    }
                    ui.tip(&hit, tile, &tip);
                }
                ui.pop();
                let n = d.slots.len();
                let (text, color) = if let Some(c) = self.counts.as_ref().map(|counts| counts[i]) {
                    if c.ambiguous {
                        (
                            format!("!  {}/{}", c.open, n),
                            th.c(sys::ORANGE).mix(th.ink, 0.2),
                        )
                    } else {
                        (
                            format!("{}/{} {}", c.open, n, tr("open")),
                            if c.open == n {
                                th.c(sys::TEAL).mix(th.ink, 0.3)
                            } else {
                                th.dim
                            },
                        )
                    }
                } else {
                    (
                        format!("{n} {}", tr(if n == 1 { "window" } else { "windows" })),
                        th.dim,
                    )
                };
                ui.cv.text(
                    &text,
                    rect(row.x + 1., row.y, row.w - 26., row.h),
                    &th.text_dim(11.).color(color).middle().trim(),
                );
                let edit_area = rect(row.right() - 25., row.y, 25., 27.);
                let edit = circle_button(
                    ui,
                    th,
                    mix(id("desks.edit"), i as u64),
                    edit_area,
                    "\u{E70F}",
                    13.,
                );
                ui.tip(&edit, edit_area, tr("Edit layout"));
                if !dragging && (hit.clicked || hit.right_clicked || edit.clicked) {
                    action = Some((i, edit.clicked || hit.right_clicked));
                }
            } else {
                let mode = if col < cards {
                    Arrangement::ALL[col]
                } else {
                    Arrangement::Current
                };
                let (title, help) = if col < cards {
                    template(ui, preview_area, mode, accent, hover);
                    (
                        mode.label(),
                        ["Keep positions", "Share space", "Focus on one"][col],
                    )
                } else {
                    if empty && cx.settings.notch_face {
                        pixo_kit::companion::illustration(ui, cx, preview_area, "\u{E710}");
                    } else {
                        ui.cv.text(
                            "\u{E710}",
                            preview_area,
                            &th.icon(19.).color(accent).center().middle(),
                        );
                    }
                    ("New layout", "Save current")
                };
                ui.cv
                    .text(tr(title), caption, &th.title(12.).middle().trim());
                ui.cv.text(tr(help), row, &th.text_dim(11.).middle().trim());
                ui.tip(&hit, tile, tr("Save your current window layout"));
                ui.pop();
                if hit.clicked {
                    add = Some(mode);
                }
            }
        }
        ui.pop();
        if add.is_some() || action.is_some() {
            ui.st.scroll(id("desk.rows")).jump(0.);
            ui.st.scroll(id("desk.absent")).jump(0.);
            cx.cmds.push(Cmd::WantKeyboard(true));
            if let (Some(mode), Some(slot)) = (add, available) {
                self.arrangement = mode;
                self.capture(slot);
            } else if let Some((slot, edit)) = action {
                if edit {
                    self.edit(slot);
                } else {
                    self.request_restore(slot);
                }
            }
            ui.animate();
        }

        if self.cancel.is_none() {
            let clear = at(0., 179., 134., 32.);
            let hit = capsule(
                ui,
                th,
                id("desks.clear"),
                clear,
                tr("Clear screen"),
                Tone::Accent,
            );
            ui.tip(&hit, clear, tr("Minimize windows on the selected displays"));
            if hit.clicked {
                self.clear_screen();
                ui.animate();
            }
        }
        let status = if !self.status.is_empty() {
            tr(&self.status)
        } else if empty {
            tr("Pick a style, then choose your windows. Nothing moves until you restore.")
        } else if max > 0 {
            tr("Scroll to browse · Click to restore")
        } else {
            tr("Click to restore. Right-click to edit.")
        };
        let detail = at(145., 177., b.w - if max > 0 { 215. } else { 145. }, 36.);
        let info = ui.interact(id("desks.status"), detail);
        ui.tip(&info, detail, status);
        ui.cv.text(
            status,
            detail,
            &th.text_dim(11.).middle().wrap().max_lines(2).trim(),
        );
    }

    fn display_picker(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let key = id("desks.monitor");
        if let Some(i) = cx.menu.picked(key) {
            if i == 0 {
                self.target = None;
            } else if let Some(display) = self.displays.get(i - 1) {
                self.target = Some(display.clone());
            }
            self.status.clear();
        }
        let current = self
            .target
            .as_ref()
            .and_then(|s| self.displays.iter().position(|d| d.same(s)));
        let name = match (&self.target, current) {
            (None, _) => tr("All displays").to_owned(),
            (_, Some(i)) => format!("{} {}", tr("Display"), i + 1),
            _ => tr("Choose display").to_owned(),
        };
        let th = cx.th;
        let hit = row_button(ui, th, key, r);
        let tint = th.accent.mix(th.ink, 0.24);
        ui.cv.fill_rrect(r, 8., tint.a(0.09));
        ui.cv.text(
            "\u{E7F4}",
            rect(r.x + 3., r.y, 24., r.h),
            &th.icon(14.).color(tint).middle().center(),
        );
        ui.cv.text(
            &name,
            rect(r.x + 30., r.y, r.w - 49., r.h),
            &th.text(12.).semibold().middle().trim(),
        );
        ui.cv.text(
            "\u{E70D}",
            rect(r.right() - 21., r.y, 18., r.h),
            &th.icon(10.).middle().center(),
        );
        ui.tip(&hit, r, tr("Choose display"));
        if hit.clicked {
            match crate::desktop::screens() {
                Ok(displays) => self.displays = displays,
                Err(e) => {
                    self.status = e.into();
                    return;
                }
            }
            let mut items =
                vec![pixo_kit::MenuItem::new(tr("All displays")).checked(self.target.is_none())];
            for (i, d) in self.displays.iter().enumerate() {
                items.push(
                    pixo_kit::MenuItem::new(&d.label(i))
                        .checked(self.target.as_ref().is_some_and(|t| t.same(d))),
                );
            }
            cx.menu.open(ui, key, r, items);
        }
    }

    fn editor(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let r = r.inset_xy(18., 0.);
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        if glyph(
            ui,
            th,
            at(0., 1., 28., 30.),
            "\u{E72B}",
            "Cancel",
            "desk.back",
        ) {
            self.home();
            ui.set_focus(0);
            cx.cmds.push(Cmd::HoldOpen(false));
            ui.animate();
            return;
        }
        let edit = field(
            ui,
            th,
            id("desk.name"),
            at(32., 1., r.w - 105., 30.),
            &mut self.name,
            tr("Layout name"),
        );
        if edit.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        if edit.changed {
            self.name = self
                .name
                .chars()
                .filter(|c| !c.is_control())
                .take(32)
                .collect();
        }
        let n = self.choices.iter().filter(|(_, on)| *on).count();
        let save = capsule(
            ui,
            th,
            id("desk.save"),
            at(r.w - 68., 1., 68., 30.),
            tr("Save"),
            Tone::Accent,
        );
        if edit.submitted || save.clicked {
            self.persist(false);
            if self.busy() {
                ui.set_focus(0);
                cx.cmds.push(Cmd::HoldOpen(false));
            }
            ui.animate();
            return;
        }
        let list = at(0., 38., r.w, 128.);
        let scroll = id("desk.rows");
        let mut reflow = false;
        ui.scroll_begin(scroll, list);
        for (i, (s, on)) in self.choices.iter_mut().enumerate() {
            let row = rect(list.x, list.y + 32. * i as f32, list.w - 9., 31.);
            if !ui.visible(row) {
                continue;
            }
            let hit = row_button(ui, th, mix(id("desk.app"), i as u64), row);
            if hit.clicked {
                if *on || n < MAX_WINDOWS {
                    *on = !*on;
                    reflow = true;
                    self.status.clear();
                } else {
                    self.status = "Choose up to 24 windows.".into();
                }
                ui.animate();
            }
            let check = rect(row.x + 2., row.y + 7., 17., 17.);
            let tint = th.c(sys::TEAL).mix(th.ink, 0.14);
            ui.cv
                .stroke_rrect(check, 5., if *on { tint } else { th.faint }, 1.);
            if *on {
                ui.cv.text(
                    "\u{E73E}",
                    check,
                    &th.icon(11.).center().middle().color(tint),
                );
            }
            self.icons.draw(
                ui,
                th,
                &s.path,
                s.live,
                rect(row.x + 29., row.cy() - 9., 18., 18.),
            );
            ui.cv.text(
                s.label(),
                rect(row.x + 57., row.y, row.w - 248., row.h),
                &th.text(12.).medium().middle().trim(),
            );
            let area = if s.maximized { Bounds::FULL } else { s.bounds };
            let pos = if s.minimized {
                "Minimized"
            } else {
                match (area.x + area.w * 0.5, area.y + area.h * 0.5) {
                    (x, y) if x < 0.38 && y < 0.38 => "Top left",
                    (x, y) if x > 0.62 && y < 0.38 => "Top right",
                    (x, y) if x < 0.38 && y > 0.62 => "Bottom left",
                    (x, y) if x > 0.62 && y > 0.62 => "Bottom right",
                    (x, _) if x < 0.38 => "Left",
                    (x, _) if x > 0.62 => "Right",
                    (_, y) if y < 0.38 => "Top",
                    (_, y) if y > 0.62 => "Bottom",
                    _ if s.maximized => "Maximized",
                    _ => "Center",
                }
            };
            ui.cv.text(
                &format!(
                    "{} {}  ·  {}  ·  {:.0} × {:.0}%",
                    tr("Display"),
                    s.screen.saturating_add(1),
                    tr(pos),
                    area.w * 100.,
                    area.h * 100.
                ),
                rect(row.right() - 190., row.y, 186., row.h),
                &th.text_dim(10.5).middle().right().trim(),
            );
            if hit.hovered {
                ui.tip(
                    &hit,
                    row,
                    &format!(
                        "{}  ·  {:.0}% {}, {:.0}% {}",
                        s.label(),
                        area.x * 100.,
                        tr("left"),
                        area.y * 100.,
                        tr("top")
                    ),
                );
            }
        }
        ui.scroll_end(
            scroll,
            list,
            32. * self.choices.len() as f32,
            &th.dim.a(0.45).into(),
        );
        if reflow {
            self.arrange(self.arrangement);
        }
        if self.status.is_empty() {
            let cycle = capsule(
                ui,
                th,
                id("desk.template"),
                at(68., 175., 117., 28.),
                tr(self.arrangement.label()),
                Tone::Plain,
            );
            ui.tip(&cycle, at(68., 175., 117., 28.), tr("Switch layout style"));
            if cycle.clicked {
                self.arrange(self.arrangement.next());
                ui.animate();
            }
            ui.cv.text(
                &format!("{n} {}", tr("selected")),
                at(0., 175., 67., 28.),
                &th.text_dim(11.).middle().trim(),
            );
            if capsule(
                ui,
                th,
                id("desk.recapture"),
                at(r.w - 194., 175., 146., 28.),
                tr("Use current windows"),
                Tone::Plain,
            )
            .clicked
            {
                self.capture(self.selected);
                ui.animate();
            }
            if self.book[self.selected].is_some()
                && glyph(
                    ui,
                    th,
                    at(r.w - 35., 175., 35., 28.),
                    "\u{E74D}",
                    "Remove layout",
                    "desk.delete",
                )
            {
                self.screen = Screen::Delete;
                ui.set_focus(0);
                cx.cmds.push(Cmd::HoldOpen(false));
                ui.animate();
            }
        } else {
            ui.cv.text(
                tr(&self.status),
                at(0., 169., r.w, 38.),
                &th.text_dim(11.5).middle().wrap(),
            );
        }
    }

    fn missing_apps(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let r = r.inset_xy(18., 0.);
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        if glyph(
            ui,
            th,
            at(0., 0., 28., 30.),
            "\u{E72B}",
            "Back",
            "desk.back",
        ) {
            self.home();
            ui.animate();
            return;
        }
        ui.cv.text(
            tr("Apps to open"),
            at(35., 0., r.w - 130., 30.),
            &th.title(14.).middle(),
        );
        if capsule(
            ui,
            th,
            id("desk.retry"),
            at(r.w - 89., 1., 89., 28.),
            tr("Retry"),
            Tone::Accent,
        )
        .clicked
        {
            self.request_restore(self.selected);
            ui.animate();
            return;
        }
        ui.cv.text(
            tr(&self.status),
            at(1., 34., r.w, 23.),
            &th.text_dim(11.5).middle().trim(),
        );
        let list = at(0., 59., r.w, 109.);
        let scroll = id("desk.absent");
        ui.scroll_begin(scroll, list);
        for (i, path) in self.missing.iter().enumerate() {
            let row = rect(list.x, list.y + 35. * i as f32, list.w - 10., 34.);
            if !ui.visible(row) {
                continue;
            }
            self.icons
                .draw(ui, th, path, None, rect(row.x, row.cy() - 10., 20., 20.));
            let name = path.rsplit('\\').next().unwrap_or("");
            ui.cv.text(
                name,
                rect(row.x + 28., row.y, row.w - 138., row.h),
                &th.text(12.).middle().trim(),
            );
            if self.permission.contains(path) {
                if capsule(
                    ui,
                    th,
                    mix(id("desk.open"), i as u64),
                    rect(row.right() - 73., row.y + 3., 73., 28.),
                    tr("Allow…"),
                    Tone::Plain,
                )
                .clicked
                {
                    self.screen = Screen::Launch(i);
                    ui.animate();
                }
            } else {
                ui.cv
                    .text(tr("Unavailable"), row, &th.text_dim(11.).right().middle());
            }
        }
        ui.scroll_end(
            scroll,
            list,
            self.missing.len() as f32 * 35.,
            &th.dim.a(0.45).into(),
        );
        ui.cv.text(
            tr("Some apps could not start. Allow only apps you recognize."),
            at(0., 173., r.w, 34.),
            &th.text_dim(11.).middle().wrap(),
        );
    }

    fn confirm(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let r = r.inset_xy(20., 0.);
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let (title, detail, button, tone) = match self.screen {
            Screen::Launch(i) => (
                "Allow this app to open with Desks?",
                self.missing[i].as_str(),
                "Allow",
                Tone::Accent,
            ),
            _ => (
                "Remove this layout?",
                "Only the layout is removed. Your apps and files will stay open.",
                "Remove",
                Tone::Danger,
            ),
        };
        ui.cv
            .text(tr(title), at(0., 4., r.w, 35.), &th.title(16.).middle());
        let list = at(0., 45., r.w, 108.);
        let key = id("desk.detail");
        ui.scroll_begin(key, list);
        let height = ui
            .cv
            .text(
                detail,
                rect(list.x, list.y, list.w - 10., 32768.),
                &th.text_dim(12.).wrap(),
            )
            .h;
        ui.scroll_end(key, list, height, &th.dim.a(0.45).into());
        if capsule(
            ui,
            th,
            id("desk.cancel"),
            at(0., 169., r.w * 0.5 - 5., 30.),
            tr("Cancel"),
            Tone::Plain,
        )
        .clicked
        {
            self.back();
            ui.animate();
        } else if capsule(
            ui,
            th,
            id("desk.accept"),
            at(r.w * 0.5 + 5., 169., r.w * 0.5 - 5., 30.),
            tr(button),
            tone,
        )
        .clicked
        {
            if let Screen::Launch(i) = self.screen {
                self.launch(i);
            } else {
                self.persist(true);
            }
            ui.animate();
        }
    }
    fn back(&mut self) {
        match self.screen {
            Screen::Launch(_) => self.screen = Screen::Missing,
            Screen::Delete => self.screen = Screen::Edit,
            _ => self.home(),
        }
    }
}
impl Page for DesksPage {
    fn horizontal_region(&self, page: Rect) -> Option<Rect> {
        (self.screen == Screen::Home && self.book.iter().flatten().count() > VISIBLE)
            .then(|| region(page))
    }
    fn shown(&mut self, _: &mut Cx) {
        self.finish();
        self.refresh();
    }
    fn hidden(&mut self) {
        self.chat_desk = None;
        self.icons = Icons::default();
        // A pending destructive or launch confirmation must be opened afresh.
        if matches!(self.screen, Screen::Delete | Screen::Launch(_)) {
            self.back();
        }
    }
    fn background(&mut self, _: &mut Settings) {
        self.finish();
    }
    fn release_graphics(&mut self) {
        self.icons = Icons::default();
    }
    fn open_section(&mut self, name: &str, _: &Settings) {
        if let Some(desk) = name.strip_prefix("chat-desk:") {
            self.restore_named(desk);
            return;
        }
        if let Some(n) = ["restore-1", "restore-2", "restore-3"]
            .iter()
            .position(|s| *s == name)
        {
            self.request_restore(n);
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.finish();
        self.receive_icons(ui);
        if cx.current && !cx.menu.is_open() && ui.input.focused && !self.busy() {
            if self.screen == Screen::Home {
                for n in 0..9 {
                    if ui.take_key(b'1' as u16 + n as u16, true, false) {
                        self.request_restore(n);
                        ui.animate();
                        break;
                    }
                }
            } else if ui.take_key(vk::ESCAPE, false, false) {
                self.back();
                ui.set_focus(0);
                cx.cmds.push(Cmd::HoldOpen(false));
                ui.animate();
            }
        }
        ui.push_disabled(self.busy() || self.demo || !cx.current);
        match self.screen {
            Screen::Home => self.dashboard(ui, cx, r),
            Screen::Edit => self.editor(ui, cx, r),
            Screen::Missing => self.missing_apps(ui, cx, r),
            _ => self.confirm(ui, cx, r),
        }
        ui.pop();
        if cx.current {
            if self.cancel.is_some()
                && (capsule(
                    ui,
                    cx.th,
                    id("desks.cancel.restore"),
                    rect(r.x + 18., r.y + 179., 134., 32.),
                    tr("Stop"),
                    Tone::Plain,
                )
                .clicked
                    || ui.take_key(vk::ESCAPE, false, false))
            {
                self.stop_waiting();
            }
            self.request_icons();
        }
    }
}
