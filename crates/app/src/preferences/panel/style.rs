use super::*;
use pixo_ui::{pt, stop, Color, Cursor};

pub(super) fn background(ui: &mut Ui, th: &Theme, r: Rect, rail: f32) {
    let accent = th.accent;
    if th.is_neon() || th.key == "mono" {
        ui.cv.fill_rect(r, &th.body);
    } else {
        let base = rgb(0x131418).mix(th.top, 0.25);
        ui.cv.fill_rect(
            r,
            Paint::diagonal(&[
                stop(0., base.mix(accent, 0.07)),
                stop(0.52, base),
                stop(1., base.mix(th.signature, 0.035)),
            ]),
        );
    }
    ui.cv
        .fill_rect(rect(0., 0., rail, r.h), Color::BLACK.a(0.24));
    ui.cv
        .fill_rect(rect(rail - 1., 0., 1., r.h), th.ink.a(0.07));
    crate::ambient::neon_header(ui, th, rect(0., 0., rail, 60.), 1.);
    let mark = rect(18., 17., 31., 31.);
    fill_shape(ui, th, mark, 9., th.accent);
    for dx in [-4., 4.] {
        ui.cv.fill_rrect(
            rect(mark.cx() + dx - 1.7, mark.cy() - 5., 3.4, 10.),
            1.7,
            th.on_accent,
        );
    }
    if rail > 100. {
        ui.cv.text(
            "Pixo",
            rect(59., 11., 130., 40.),
            &th.text(19.).semibold().middle(),
        );
        ui.cv
            .text("3.0", rect(103., 14., 65., 38.), &th.text_dim(11.).middle());
    }
}

impl Form<'_, '_, '_> {
    pub(super) fn shape_preview(&mut self, s: &mut Settings, sizes: crate::shape::Sizes) {
        use crate::shape::{ClosedStyle, EXPANDED};
        let b = rect(self.area.x, self.y, self.area.w - 10., 85.);
        self.y += 95.;
        let line = sizes.style == ClosedStyle::Line;
        let size = if line { sizes.slim } else { sizes.idle };
        let scale = ((b.w - 28.) / 340.).min(1.);
        let travel = (b.w - 28. - size.w * scale).max(0.);
        let zone = rect(b.x, b.y, b.w, b.h - 26.);
        let drag = self.ui.drag_interact(id("prefs.shape.offset"), zone);
        if drag.hovered {
            self.ui.cursor(Cursor::Hand);
            self.ui.tip(&drag, zone, &t("Horizontal offset"));
        }
        if drag.double_clicked {
            s.pos_x = 0.;
        } else if travel > 0. && (drag.held || drag.clicked) {
            let offset = (self.ui.mouse().x - b.cx()) * 2. / travel;
            s.pos_x = ((offset.clamp(-1., 1.) * 20.).round() / 20.) as f64;
        }
        let x = b.x + 14. + travel * (0.5 + 0.5 * s.pos_x.clamp(-1.,1.) as f32);
        let body = rect(x, b.y + sizes.gap * scale, size.w * scale, size.h * scale);
        self.ui.cv.fill_rect(b, self.th.ink.a(0.065));
        let color = self.th.accent.a(s.body_opacity.clamp(40,100) as f32 / 100.);
        fill_shape(self.ui, self.th, body, body.h * 0.5, color);
        if sizes.style == ClosedStyle::Notch {
            self.ui.cv.fill_rect(rect(body.x, body.y, body.w, body.h * 0.5), color);
        }
        let label = format!("{}  {:.0} × {:.1}     ·     {}  {:.0} × {:.0}",
            t("Closed"), size.w, size.h, t("Open"), EXPANDED.w * sizes.k, EXPANDED.h * sizes.k);
        self.ui.cv.text(&label, rect(b.x,b.bottom()-26.,b.w,24.), &self.th.text(12.).middle().center());
    }

    // Small previews use the real palette and show the controls at a glance.
    pub(super) fn particles(&mut self, s: &mut Settings) {
        use crate::ambient;
        let names = ["Particle shape", "Particle colors", "Particle speed (%)", "Particle density (%)"];
        let show = names.map(|name| self.visible(3, name) || self.visible(3, "Particles"));
        if !show.contains(&true) { return; }
        self.group(3, "Particles");
        let sample = rect(self.area.x, self.y + 3., self.area.w - 10., 74.);
        self.y += 84.;
        let p = &mut s.particles;
        if show[0] { self.choice(names[0], &mut p.shape, ambient::SHAPES); }
        if show[1] { self.choice(names[1], &mut p.colors, ambient::COLORS); }
        if show[2] {
            if let Some(v) = self.number(names[2], p.speed as f64, 0., 200., 10.) {
                p.speed = v as u16;
            }
        }
        if show[3] {
            if let Some(v) = self.number(names[3], p.density as f64, 0., 150., 10.) {
                p.density = v as u16;
            }
        }
        if self.ui.visible(sample) {
            self.ui.push_clip_rrect(sample, 10.);
            self.ui.cv.fill_rect(sample, &self.th.body);
            ambient::draw(self.ui, self.th, p, sample, false, pixo_kit::pages::HOME, true);
            self.ui.pop();
        }
    }

    pub(super) fn themes(&mut self, s: &mut Settings) {
        let cols = if self.area.w < 470. { 2 } else { 3 };
        let gap = 10.;
        let w = (self.area.w - 10. - gap * (cols - 1) as f32) / cols as f32;
        let hour = pixo_core::time::local_now().hour;
        for (i, key) in theme::ORDER.iter().enumerate() {
            let sample = Theme::for_key(key, hour);
            let active = self.th.key == *key;
            let b = rect(
                self.area.x + (i % cols) as f32 * (w + gap),
                self.y + (i / cols) as f32 * 95.,
                w,
                85.,
            );
            let control = mix(id("prefs.theme"), i as u64);
            let resp = self.ui.interact(control, b);
            if resp.hovered {
                self.ui.cursor(Cursor::Hand);
            }
            let hover = self.ui.feedback(mix(control, 1), &resp, 0.78);
            fill_shape(self.ui, self.th, b, 10., &sample.body);
            fill_shape(
                self.ui,
                self.th,
                b,
                10.,
                sample.accent.a(0.045 + 0.05 * hover),
            );
            let border = if active {
                self.th.accent
            } else {
                self.th.ink.a(0.12 + 0.23 * hover)
            };
            pixo_kit::stroke_shape(
                self.ui,
                self.th,
                b.inset(0.75),
                10.,
                border,
                if active { 1.6 } else { 1. },
            );
            let y = b.y + 26.;
            let left = b.x + 15.;
            fill_shape(
                self.ui,
                &sample,
                rect(left, y - 10., 29., 20.),
                6.,
                sample.accent,
            );
            self.ui.cv.text(
                "\u{E701}",
                rect(left, y - 10., 29., 20.),
                &TextStyle::icon(12., sample.on_accent),
            );
            for (i, glyph) in ["\u{E702}", "\u{E709}"].iter().enumerate() {
                let box_ = rect(left + 35. + 35. * i as f32, y - 10., 29., 20.);
                fill_shape(self.ui, &sample, box_, 6., sample.ink.a(0.12));
                self.ui
                    .cv
                    .text(glyph, box_, &TextStyle::icon(12., sample.ink));
            }
            if active {
                self.ui.cv.text(
                    "\u{E73E}",
                    rect(b.right() - 36., b.y + 11., 25., 26.),
                    &TextStyle::icon(13., sample.accent),
                );
            }
            self.ui.cv.text(
                &t(sample.name),
                rect(left, b.y + 45., w - 28., 29.),
                &sample.text(13.).semibold().middle().trim(),
            );
            if resp.clicked && !active {
                s.theme = key.to_string();
                s.neon = *key == "neon";
                self.changed = true;
            }
        }
        self.y += theme::ORDER.len().div_ceil(cols) as f32 * 95. + 8.;
    }

    pub(super) fn group(&mut self, page: usize, title: &str) {
        if self.page != page || !self.query.is_empty() {
            return;
        }
        if self.y != self.area.y {
            self.y += 13.;
        }
        let b = rect(self.area.x + 5., self.y, self.area.w - 20., 27.);
        self.ui.cv.text(
            &t(title),
            b,
            &self.th.text(12.).semibold().middle().color(self.th.accent),
        );
        self.y += 32.;
    }

    pub(super) fn number(
        &mut self,
        name: &str,
        n: f64,
        min: f64,
        max: f64,
        step: f64,
    ) -> Option<f64> {
        let b = self.next();
        let alert_duration = name == "Notification duration";
        let duration = matches!(name, "Opening duration" | "Closing duration");
        if b.w < 440. && !duration && !alert_duration && name != "Notification volume (%)" {
            return self.stepper(name, n, min, max, step, b);
        }
        let width = (b.w * 0.36).min(250.);
        let track = rect(b.right() - width - 76., b.cy() - 12., width, 24.);
        self.label(b, name, "", width + 78.);
        let k = id(name);
        let res = self.ui.drag_interact(k, track);
        if res.hovered || res.held {
            self.ui.cursor(Cursor::Hand);
        }
        let mut value = n;
        if res.held || res.pressed {
            let f = ((self.ui.mouse().x - track.x - 6.) / (width - 12.)).clamp(0., 1.);
            value = (min + ((max - min) * f as f64 / step).round() * step).clamp(min, max);
            value = (value * 100.).round() / 100.;
        }
        let f = ((value - min) / (max - min)).clamp(0., 1.) as f32;
        let x = track.x + 6. + (width - 12.) * f;
        self.ui.cv.fill_rrect(
            rect(track.x + 6., b.cy() - 2., width - 12., 4.),
            2.,
            self.th.ink.a(0.16),
        );
        self.ui.cv.fill_rrect(
            rect(track.x + 6., b.cy() - 2., (width - 12.) * f, 4.),
            2.,
            self.th.accent,
        );
        let hover = self.ui.feedback(mix(k, 111), &res, 0.78);
        self.ui
            .cv
            .fill_circle(pt(x, b.cy()), 6. + hover, self.th.accent);
        self.ui.cv.text(
            &if alert_duration {
                format!("{value:.1} s")
            } else if duration {
                format!("{value:.2} s")
            } else if name.contains("(%)") {
                format!("{value:.0}%")
            } else {
                ((value * 100.).round() / 100.).to_string()
            },
            rect(b.right() - 68., b.y, 50., b.h),
            &self.th.number(13.).right().middle(),
        );
        if value != n || (alert_duration && res.pressed) {
            self.changed = true;
            Some(value)
        } else {
            None
        }
    }
}
