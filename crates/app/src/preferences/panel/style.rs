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
    let mark = rect(if rail < 100. { 14. } else { 18. }, 17., 31., 31.);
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
            rect(59., 11., 61., 40.),
            &th.text(19.).semibold().middle().trim(),
        );
        ui.cv
            .text(env!("CARGO_PKG_VERSION"), rect(122., 11., rail-134., 40.), &th.text_dim(11.).middle().trim());
    }
}

// The preferences window has its own surface. The notch tooltip pass
// cannot paint the hints registered by controls in this window.
pub(super) fn hint(ui: &mut Ui, th: &Theme, window: Rect, rail: f32) {
    let Some((tip, level)) = ui.visible_hint() else { return };
    let anchor = tip.anchor;
    if !ui.contains_mouse(anchor) || ui.input.down[0] {
        return;
    }
    let text = tip.text.clone();
    let st = th.text(12.).line_height(17.).wrap();
    let size = ui.cv.measure(&text, &st, (window.w - 40.).min(300.));
    let w = size.w.ceil() + 21.;
    let h = size.h.ceil() + 13.;
    let (x, y) = if anchor.right() <= rail {
        (rail + 4., anchor.cy() - h / 2.)
    } else {
        let above = anchor.y - h - 6.;
        (anchor.cx() - w / 2., if above >= 8. { above } else { anchor.bottom() + 6. })
    };
    let r = rect(x.round().clamp(8., (window.w - w - 8.).max(8.)),
                 y.round().clamp(8., (window.h - h - 8.).max(8.)), w, h);
    let radius = if th.is_neon() { 4. } else { th.radius(8.) };
    if level < 1. { ui.animate(); }
    ui.push_alpha(level);
    ui.cv.fill_rrect(r, radius, th.sheet);
    ui.cv.stroke_rrect(r, radius, th.sheet_edge, 1.);
    ui.cv.text(&text, r.inset_xy(10., 6.), &st);
    ui.pop();
}

#[derive(Default)]
pub(super) struct Resize {
    x:f32, y:f32, width:f32, height:f32, offset:f64, scale:f32, travel:f32,
}

impl Form<'_, '_, '_> {
    pub(super) fn shape_preview(&mut self, s: &mut Settings, sizes: crate::shape::Sizes) {
        use crate::shape::{ClosedStyle, EXPANDED, MIN_WIDTH, MAX_WIDTH, MIN_HEIGHT, MAX_HEIGHT, MIN_LINE, MAX_LINE};
        let b = rect(self.area.x, self.y, self.area.w - 10., 166.);
        self.y += 176.;
        if !self.ui.visible(b) {return;}
        let line = sizes.style == ClosedStyle::Line;
        let size = if line { sizes.slim } else { sizes.idle };
        let scale = ((b.w - 28.) / size.w).min(1.);
        let travel = (b.w - 28. - size.w * scale).max(0.);
        let x = b.x + 14. + travel * (0.5 + 0.5 * s.pos_x.clamp(-1.,1.) as f32);
        let body = rect(x.round(), b.y + sizes.gap*scale, size.w, size.h);
        self.ui.cv.fill_rrect(b, 10., self.th.ink.a(0.065));
        let shown = rect(body.x,body.y,body.w*scale,body.h*scale);
        let m=self.ui.mouse();
        let original=(s.pos_x,s.notch_width,s.notch_height,s.line_length,s.line_thickness);
        // With the face hidden the readings occupy the whole interior.
        // Leave the preview surround available for horizontal positioning.
        let surround = self.page==IDLE_PAGE && !line && s.idle_info() && !s.closed_face()
            && !shown.inset(-10.).contains(m);
        let side=9_f32.min(shown.w * 0.25);
        let center=rect(shown.x+side,shown.y,shown.w-2.*side,(shown.h-5.).max(if line {shown.h} else {8.}));
        let zones=[
            (rect(shown.x-10.,shown.y,10.+side,shown.h.max(14.)),Cursor::SizeWE,if line {"Line length"}else{"Custom notch width"}),
            (rect(shown.right()-side,shown.y,10.+side,shown.h.max(14.)),Cursor::SizeWE,if line {"Line length"}else{"Custom notch width"}),
            (rect(center.x,center.bottom(),center.w,15.),Cursor::SizeNS,if line {"Line thickness"}else{"Custom notch height"}),
            (if line || surround {rect(b.x,b.y,b.w,b.h-36.)} else {center},Cursor::SizeAll,"Horizontal offset")
        ];
        // Later interactions win hover. Give edge grips priority over the
        // larger positioning area, especially for a very thin line.
        for (i,(zone,cursor,label)) in zones.into_iter().enumerate().rev(){
            let drag=self.ui.drag_interact(mix(id("prefs.shape.handle"),i as u64),zone);
            if drag.hovered || drag.held {
                self.ui.cursor(cursor);
                self.ui.tip(&drag,zone,&t(label));
            }
            if i<3 {
                let ink=if drag.hovered || drag.held {self.th.accent} else {self.th.ink.a(0.48)};
                let grip=if i==2 {
                    let width = (shown.w * 0.44).clamp(10., 26.);
                    rect(zone.cx()-width/2.,shown.bottom()+if line {6.} else {3.},width,3.)
                }
                    else {rect(zone.cx()+if i==0 {-6.} else {3.},shown.cy().max(b.y+6.)-6.,3.,12.)};
                self.ui.cv.fill_rrect(grip,1.5,ink);
            }
            let r=&mut *self.resize;
            if drag.pressed {
                *r=Resize{x:m.x,y:m.y,width:size.w,height:size.h,offset:s.pos_x,scale,travel};
            }
            if drag.double_clicked && i==3 {s.pos_x=0.;}
            else if (drag.held || drag.clicked) && r.scale>0. {
                let dx=m.x-r.x;
                match i {
                    0|1 if dx!=0. || drag.held => {
                        let dir=if i==0 {-1.} else {1.};
                        let leverage=(1. - dir*r.offset as f32).max(0.25);
                        let width=(r.width+2.*dir*dx/(r.scale*leverage)).round().clamp(MIN_WIDTH,MAX_WIDTH) as f64;
                        if line {s.line_length=width;} else {s.notch_width=width;}
                    }
                    2 if line => {
                        let h=r.height+(m.y-r.y)/r.scale;
                        s.line_thickness=((h*2.).round()*0.5).clamp(MIN_LINE,MAX_LINE) as f64;
                    }
                    2|3 if i==2 || (!line && (m.y-r.y).abs()>dx.abs().max(2.)) => {
                        s.notch_height=(r.height+(m.y-r.y)/r.scale).round().clamp(MIN_HEIGHT,MAX_HEIGHT) as f64;
                    }
                    3 if r.travel>0. && dx!=0. => s.pos_x=(r.offset+2.*(dx/r.travel) as f64).clamp(-1.,1.),
                    _=>{}
                }
            }
        }
        self.changed |= original!=(s.pos_x,s.notch_width,s.notch_height,s.line_length,s.line_thickness);
        self.ui.push_zoom(scale, body.pos());
        let opacity = s.body_opacity.clamp(40,100) as f32 / 100.;
        if line {
            crate::view::line::draw(&mut self.ui.cv, self.th, body, opacity, s.line_progress.then_some(0.42));
        } else {
            let radius = size.h.min(size.w)*0.5;
            let top = if sizes.style==ClosedStyle::Notch {0.} else {radius};
            self.ui.cv.fill_rrect4(body, [top,top,radius,radius],self.th.top.a(opacity));
            let now=pixo_core::time::local_now();
            if s.closed_face() {
                let hat=crate::outfit::current(&s.face_outfit,now.month,now.day);
                let mut face = crate::face::Reactions::default();
                face.configure(s);
                crate::face::draw(self.ui, self.th, body, false, 0., hat, &face);
            }
            if s.idle_info() {
                let live=crate::view::Live {battery:Some((0.82,false)),cpu:Some(24.),..Default::default()};
                let sample=crate::idle::Data::sample();
                if self.page==IDLE_PAGE {
                    self.changed |= self.reorder.draw(self.ui,self.th,body,s,&now,&live,&sample,5./scale);
                } else {
                    crate::idle::draw(self.ui,self.th,body,s,&now,&live,&sample,None,false);
                }
            }
        }
        self.ui.pop();
        if shown.bottom()<b.y+102. {
            let count = crate::idle::FIELDS.iter().filter(|(key, _)| s.idle_part(key)).count();
            let hint = if s.idle_info() && crate::idle::visible_capacity(body, s.closed_face(), false) < count {
                "Use Adjust to fit all readings"
            } else if self.page == IDLE_PAGE && count > 1 { "Drag readings to reorder" } else { "Drag the edges to resize" };
            self.ui.cv.text(&t(hint),rect(b.x+10.,b.bottom()-56.,b.w-20.,16.),&self.th.text_dim(11.).center().middle().trim());
        }
        let label = format!("{}  {:.0} × {:.1}     ·     {}  {:.0} × {:.0}",
            t("Closed"), size.w, size.h, t("Open"), EXPANDED.w * sizes.k, EXPANDED.h * sizes.k);
        if self.page==IDLE_PAGE && !line && (*self.order_open || (s.idle_info() && s.closed_parts.len()>1)) {
            let button=rect(b.right()-108.,b.bottom()-32.,99.,26.);
            if capsule(self.ui,self.th,id("idle.order"),button,&t(if *self.order_open {"Done"}else{"Edit order"}),Tone::Selected).clicked {
                *self.order_open=!*self.order_open;
                self.ui.st.scroll(id("prefs.body")).jump(0.);
                self.ui.animate();
            }
            self.ui.cv.text(&label, rect(b.x+12.,b.bottom()-32.,b.w-126.,26.), &self.th.text(12.).middle().trim());
        } else {
            self.ui.cv.text(&label, rect(b.x,b.bottom()-26.,b.w,24.), &self.th.text(12.).middle().center());
        }
    }

    pub(super) fn particles(&mut self, s: &mut Settings) {
        use crate::ambient;
        use pixo_core::settings::Particles;
        if self.query.is_empty() && self.page != 3 { return; }
        let neon = s.neon || s.theme == "neon";
        let mono = !neon && s.theme == "mono";
        let names = [
            "Particle shape", "Particle colors", "Particle speed (%)", "Particle density (%)",
            "X · Left / right", "Y · Down / up", "Z · Away / closer", "Rotation (°/s)",
            "Background light", "Light intensity (%)", "Light speed (%)", "Digital rain",
        ];
        let tabs = ["Particles", "Motion", "Lighting"];
        let normal = self.query.is_empty();
        let toggle_match = !normal && self.visible(3, "Show particles");
        let mut show = [false; 12];
        if !normal {
            for (i, name) in names.iter().enumerate() {
                show[i] = (i != 11 || neon) && (self.visible(3, name) || self.visible(3, tabs[i / 4]));
            }
            if !toggle_match && !show.contains(&true) { return; }
        }
        self.group(3, "Background effects");
        let sample = rect(self.area.x, self.y + 3., self.area.w - 10., 94.);
        self.y += 105.;
        let theme = Theme::from_settings(s, pixo_core::time::local_now().hour);
        let p = if neon { &mut s.neon_particles } else if mono { &mut s.mono_particles } else { &mut s.particles };
        if normal {
            let labels = tabs.map(t);
            let bar = rect(sample.x, self.y, sample.w - 78., 29.);
            if let Some(tab) = pixo_kit::tab_segment(self.ui, self.th, id("effects.mode"), bar,
                &labels.each_ref().map(String::as_str), *self.effects_tab) {
                *self.effects_tab = tab;
            }
            let reset = rect(bar.right() + 6., bar.y, 72., bar.h);
            if capsule(self.ui, self.th, id("effects.reset"), reset, &t("Reset"), Tone::Plain).clicked {
                *p = if neon { Particles::neon() } else if mono { Particles::mono() } else { Particles::default() };
                self.changed = true;
            }
            self.y += 36.;
            show[*self.effects_tab * 4..][..4].fill(true);
        }
        if show[0] || toggle_match || (normal && !p.enabled && *self.effects_tab == 1) {
            self.toggle("Show particles", "", &mut p.enabled);
        }
        if show[0] { self.choice(names[0], &mut p.shape, ambient::SHAPES); }
        if show[1] { self.choice(names[1], &mut p.colors, ambient::COLORS); }
        if show[2] {
            if let Some(v) = self.number(names[2], p.speed as f64, 0., 200., 1.) { p.speed = v as u16; }
        }
        if show[3] {
            if let Some(v) = self.number(names[3], p.density as f64, 0., 150., 1.) { p.density = v as u16; }
        }
        for (i, value) in [&mut p.horizontal, &mut p.vertical, &mut p.depth, &mut p.spin].into_iter().enumerate() {
            let limit = if i == 3 { 180. } else { 100. };
            if show[4 + i] {
                if let Some(v) = self.number(names[4 + i], *value as f64, -limit, limit, 1.) {
                    *value = v as i16;
                }
            }
        }
        if show[8] { self.choice(names[8], &mut p.lighting, ambient::LIGHTING); }
        if show[9] {
            if let Some(v) = self.number(names[9], p.brightness as f64, 0., 150., 1.) { p.brightness = v as u16; }
        }
        if show[10] {
            if let Some(v) = self.number(names[10], p.tempo as f64, 0., 200., 1.) { p.tempo = v as u16; }
        }
        if neon && show[11] { self.toggle(names[11], "Japanese characters fall behind the particles", &mut p.rain); }
        if self.ui.visible(sample) {
            self.ui.push_clip_rrect(sample, 10.);
            self.ui.cv.fill_rect(sample, &theme.body);
            ambient::draw(self.ui, &theme, p, self.motion, sample, false, pixo_kit::pages::HOME, true);
            if p.enabled && p.density == 0 && *self.effects_tab != 2 {
                self.ui.cv.text(&t("Raise particle density to see motion"), sample, &theme.text(12.).middle().center().trim());
            }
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
            // Keep Mixer and its playback selectors on one standard-height page.
            self.y += if page == 4 { 7. } else { 13. };
        }
        let b = rect(self.area.x + 16., self.y, self.area.w - 42., 27.);
        self.ui.cv.fill_rrect(rect(b.x - 10., b.y + 8., 3., 11.), 1.5, self.th.accent);
        self.ui.cv.text(
            &t(title),
            b,
            &self.th.text(12.).semibold().middle().trim().color(self.th.ink.mix(self.th.accent, 0.4)),
        );
        self.y += 32.;
    }

    // Keep the thumb exactly under the pointer. Only the surrounding focus
    // ring eases in and out as input switches between keyboard and mouse.
    pub(super) fn slider_rail(
        &mut self,
        res: &pixo_ui::Response,
        focused: bool,
        rail: Rect,
        fraction: f32,
        origin: f32,
        tint: Color,
    ) {
        let hover = self.ui.feedback(mix(res.id, 111), res, 0.68);
        let focus = self.ui.fade(mix(res.id, 112), focused, 0.11);
        let ring = focus.max(hover * 0.72);
        if self.th.is_neon() {
            pixo_kit::neon_level(self.ui, rail, fraction, origin, tint, ring);
            return;
        }
        let x = rail.x + rail.w * fraction;
        let y = rail.cy();
        let start = rail.x + rail.w * origin;
        self.ui.cv.fill_rrect(rail, 2., self.th.ink.a(0.16));
        self.ui.cv.fill_rrect(rect(start.min(x), rail.y, (x - start).abs(), rail.h), 2., tint);
        if ring > 0.01 {
            self.ui.cv.fill_circle(pt(x, y), 6. + 4. * ring, tint.a(0.21 * ring));
        }
        self.ui.cv.fill_circle(pt(x, y), 6. + hover, tint);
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
        if !self.ui.visible(b) && self.ui.st.active == 0 { return None; }
        let alert_duration = name == "Notification duration";
        let duration = matches!(name, "Opening duration" | "Closing duration");
        // A compact stepper works for short lists, but a 512 px width or a
        // monthly budget should still be adjustable with one drag.
        let narrow = b.w < 480.;
        if b.w < 440. && !duration && !alert_duration && (max - min) / step <= 12. {
            return self.stepper(name, n, min, max, step, b);
        }
        let (track, readout) = if narrow {
            let caption = rect(b.x, b.y, b.w, 24.);
            self.label(caption, name, "", 68.);
            (rect(b.x + 10., b.y + 23., b.w - 20., 24.), caption)
        } else {
            let width = (b.w * 0.36).min(250.);
            self.label(b, name, "", width + 78.);
            (rect(b.right() - width - 76., b.cy() - 12., width, 24.), b)
        };
        self.volume_tracks.push(self.ui.to_window(track));
        let width = track.w;
        let y = track.cy();
        let k = id(name);
        let res = self.ui.drag_interact(k, track);
        if res.hovered || res.held {
            self.ui.cursor(Cursor::Hand);
            self.ui.tip(&res, track, &t("Drag, scroll or use the arrow keys. Home and End jump to the limits."));
        }
        let mut value = n;
        if res.held || res.pressed || res.clicked {
            let f = ((self.ui.mouse().x - track.x - 6.) / (width - 12.)).clamp(0., 1.);
            value = (min + ((max - min) * f as f64 / step).round() * step).clamp(min, max);
            value = (value * 100.).round() / 100.;
        }
        if res.pressed {
            self.ui.set_focus(k);
        } else if self.ui.has_focus(k) && self.ui.input.pressed[0] {
            self.ui.set_focus(0);
        }
        let wheel = self.slider_steps(k, track);
        if wheel != 0 && !res.held && !res.pressed {
            value = (((value + step * wheel as f64) * 100.).round() / 100.).clamp(min, max);
        }
        let focused = self.ui.has_focus(k) && !self.menu.is_open() && self.ui.visible(track);
        if focused && !res.held {
            for (vk, dir) in [(37, -1.), (40, -1.), (39, 1.), (38, 1.)] {
                while self.ui.take_key(vk, false, false) {
                    value = (((value + step * dir) * 100.).round() / 100.).clamp(min, max);
                }
            }
            if self.ui.take_key(36, false, false) { value = min; }
            if self.ui.take_key(35, false, false) { value = max; }
        }
        let f = ((value - min) / (max - min)).clamp(0., 1.) as f32;
        let rail = rect(track.x + 6., y - 2., width - 12., 4.);
        let origin = if min == -max {
            self.ui.cv.fill_rect(rect(track.cx() - 0.5, y - 5., 1., 10.), self.th.ink.a(0.55));
            0.5
        } else { 0. };
        self.slider_rail(&res, focused, rail, f, origin, self.th.accent);
        self.ui.cv.text(
            &if alert_duration {
                format!("{value:.1} s")
            } else if duration {
                format!("{value:.2} s")
            } else if name.contains("(%)") || matches!(name, "Background blur" | "Background clarity"
                | "Face expression intensity" | "Reaction frequency" | "Head movement") {
                format!("{value:.0}%")
            } else if matches!(name, "Custom notch width" | "Custom notch height" | "Line length" | "Line thickness" | "Island gap" | "Line gap" | "GIF width") {
                format!("{value} px")
            } else if name == "GIF frame rate" {
                format!("{value} fps")
            } else if name == "GIF seconds" {
                format!("{value} s")
            } else if matches!(name, "Daily budget" | "Monthly budget") {
                if value == 0. { t("Off") } else { format!("${value}") }
            } else if name == "Stop after minutes" && value == 0. {
                t("Off")
            } else if name == "Speaking rate" {
                format!("{value:.2}×")
            } else {
                ((value * 100.).round() / 100.).to_string()
            },
            rect(readout.right() - 68., readout.y, 52., readout.h),
            &self.th.number(13.).right().middle(),
        );
        if value != n || (alert_duration && res.pressed) {
            self.changed = true;
            Some(value)
        } else {
            None
        }
    }

    // A touchpad can deliver several packets per detent. Keep each control's
    // remainder separate and drop it immediately when direction changes.
    pub(super) fn slider_steps(&mut self, key: pixo_ui::Id, track: Rect) -> i32 {
        let delta = self.ui.wheel_over(track);
        if delta == 0. || self.menu.is_open() || self.ui.st.active != 0 {
            return 0;
        }
        let now = self.ui.st.time as f32;
        let last = std::mem::replace(self.ui.keep(mix(key, 71), now), now);
        let pending = self.ui.keep(mix(key, 72), 0_f32);
        if now - last > 0.35 || pending.signum() != delta.signum() {
            *pending = 0.;
        }
        *pending += (delta * 120.).round();
        let steps = (*pending / 120.) as i32;
        *pending %= 120.;
        steps
    }
}
