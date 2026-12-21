//! The launcher's greeting is separate from the Search page's two-column overview.
use super::*;
use pixo_kit::fill_shape;
use pixo_ui::{pt, Stroke, TextStyle};

fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=4 => "Up late?",
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

pub(super) const IDEAS: [(&str, &str); 6] = [
    ("\u{E8A5}", "Summarise a document"),
    ("\u{E774}", "Today's top news"),
    ("\u{E8B7}", "Find a file"),
    ("\u{ECAA}", "Open an app"),
    ("\u{E715}", "Write a short reply email"),
    ("\u{E8F1}", "Explain this simply"),
];

impl ChatPanel {
    pub(super) fn welcome(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let now = pixo_core::time::local_now();
        let th = cx.th;
        let entered = *self.appeared.get_or_insert(ui.st.time);
        let elapsed = (ui.st.time - entered).max(0.) as f32;
        let reduced = ui.st.reduce_motion;
        let scale = ((r.h - 45.) / 146.).clamp(0.28, 1.);
        let center = pt(r.cx(), r.cy() - 21.);
        let b = rect(
            center.x - 34. * scale,
            center.y - 32. * scale,
            68. * scale,
            64. * scale,
        );
        let hit = ui.interact(id("chat.face"), b);
        if cx.settings.notch_face {
            self.face.interact(ui, &hit);
        }
        let typing = !self.prompt.trim().is_empty();
        if cx.settings.notch_face {
            self.face.welcome(ui, entered, typing);
        }
        let (hint, color) = match assistant::request(self.prompt.trim()) {
            Request::Web(_) => ("Search the web", pixo_ui::rgb(0x51c8fa)),
            Request::Chat if !typing => (
                if cx.settings.ai_tools {
                    "Ask anything, or tell me what to do on your PC."
                } else {
                    "Ask me anything."
                },
                th.accent,
            ),
            Request::Chat => ("Ask Pixo", th.accent),
            _ => ("On this PC", pixo_ui::rgb(0x62d7ad)),
        };
        let lit = self.prompt.chars().take(60).count();
        ui.push_zoom(scale, center);
        for i in 0..60 {
            let angle = i as f32 * std::f32::consts::TAU / 60.;
            let (sin, cos) = angle.sin_cos();
            let p = |a: f32| pt(center.x + a * sin, center.y - a * cos);
            let major = i % 5 == 0;
            ui.cv.line(
                p(if major { 54. } else { 57. }),
                p(61.),
                color.a(if i < lit {
                    0.96
                } else if major {
                    0.52
                } else {
                    0.24
                }),
                &Stroke::round(if major { 1.65 } else { 1.15 }),
            );
        }
        if !reduced {
            let dt = (ui.st.time - self.orbit_at).clamp(0., 0.08) as f32;
            self.orbit = (self.orbit + dt * if typing { 86. } else { 24. }) % 360.;
            self.orbit_at = ui.st.time;
            ui.wake_in(1. / 30.);
        }
        let angle = self.orbit - 125.;
        for i in 0..8 {
            ui.cv.arc(
                center,
                65.,
                angle - 64. + i as f32 * 8.,
                8.6,
                color.a(0.06 + 0.82 * ((i + 1) as f32 / 8.).powf(1.6)),
                &Stroke::round(1.6),
            );
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        ui.cv.fill_circle(
            pt(center.x + 65. * cos, center.y + 65. * sin),
            2.5,
            color.mix(th.ink, 0.45),
        );
        ui.cv.fill_ellipse(
            pt(center.x, center.y + 37.),
            25.,
            3.,
            pixo_ui::Color::BLACK.a(0.25),
        );
        let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
        let size = if reduced {
            1.
        } else {
            1. - (1. - elapsed / 0.32).clamp(0., 1.).powi(3) * 0.35
        };
        ui.push_zoom(3.25 * size, center);
        if cx.settings.notch_face {
            crate::face::draw(
                ui,
                th,
                rect(center.x - 55., center.y - 23., 110., 46.),
                false,
                0.,
                hat,
                &self.face,
            );
        } else {
            ui.cv.text(
                "\u{E945}",
                rect(center.x - 10., center.y - 10., 20., 20.),
                &th.icon(15.).center().middle().color(th.accent),
            );
        }
        ui.pop();
        ui.pop();
        let y = center.y + 69. * scale;
        let hello = t(greeting(now.hour as u32));
        let hello = if th.is_neon() {
            hello.trim_end_matches('?').to_uppercase()
        } else {
            hello
        };
        let mut words = hello.clone();
        if !reduced && elapsed < 0.5 {
            let shown = (elapsed * 2. * hello.chars().count() as f32) as usize;
            words = hello
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    if c == ' ' || i < shown {
                        c
                    } else {
                        b"01+*/="[(i + (elapsed * 28.) as usize) % 6] as char
                    }
                })
                .collect();
        }
        ui.cv.text(
            &words,
            rect(r.x, y, r.w, 22.),
            &th.text(16.).semibold().center().middle().trim(),
        );
        let line = t(hint);
        let count = if reduced || typing {
            usize::MAX
        } else {
            ((elapsed - 0.34).max(0.) * 64.) as usize
        };
        let shown: String = line.chars().take(count).collect();
        ui.cv.text(
            &shown,
            rect(r.x, y + 22., r.w, 18.),
            &th.text(11.5)
                .color(if typing { color } else { th.dim })
                .center()
                .middle()
                .trim(),
        );
    }

    pub fn overview(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> bool {
        self.poll_recent(cx.settings.ai_history);
        let th = cx.th;
        let mut open = false;
        if !cx.settings.ai_chat {
            if capsule(
                ui,
                th,
                id("chat.enable"),
                rect(r.cx() - 85., r.cy() - 16., 170., 32.),
                &t("AI chat settings"),
                Tone::Plain,
            )
            .clicked
            {
                cx.cmds.push(Cmd::OpenPrefs("ai".into()));
            }
            return false;
        }
        let mut go = input(
            ui,
            cx,
            "chat.prompt",
            rect(r.x, r.y, r.w - 84., 34.),
            &mut self.prompt,
            "Ask anything",
        )
        .1;
        let tab = rect(r.right() - 78., r.y + 5., 38., 24.);
        let promote = row_button(ui, th, id("overview.tab"), tab);
        fill_shape(
            ui,
            th,
            tab,
            5.,
            th.ink.a(if promote.hovered { 0.13 } else { 0.065 }),
        );
        ui.cv.text("Tab", tab, &th.text(11.).middle().center());
        ui.tip(&promote, tab, &t("Open full chat without sending"));
        if promote.clicked {
            if cx.settings.ai_history {
                self.resume();
            }
            open = true;
        }
        go |= pixo_kit::circle_button(
            ui,
            th,
            id("chat.go"),
            rect(r.right() - 34., r.y, 34., 34.),
            "\u{E72A}",
            15.,
        )
        .clicked;
        if go {
            open = true;
            if !self.prompt.trim().is_empty() {
                self.submit_prompt(ui, cx);
            }
        }
        for (i, label) in ["Recent chats", "Ideas"].iter().enumerate() {
            ui.cv.text(
                &t(label),
                rect(r.x + 203. * i as f32, r.y + 39., 180., 22.),
                &th.text_dim(11.).semibold().middle(),
            );
        }
        if cx.settings.ai_history && !self.recent.is_empty() {
            for (i, info) in self.recent.iter().take(2).enumerate() {
                let b = rect(r.x, r.y + 64. + 50. * i as f32, 193., 45.);
                fill_shape(ui, th, b, 8., th.ink.a(0.05));
                if row_button(ui, th, id("overview.recent") + i as u64, b).clicked
                    && self.pending.is_none()
                {
                    self.attachment = Default::default();
                    self.layout = Default::default();
                    self.rich.truncate(0);
                    self.trail_open.clear();
                    self.chat = chat_store::load(&info.id);
                    self.jump_to_reply = true;
                    self.local = None;
                    open = true;
                }
                ui.cv.text(
                    "\u{E8BD}",
                    rect(b.x + 4., b.y, 25., b.h),
                    &TextStyle::icon(14., th.accent),
                );
                ui.cv.text(
                    &info.title,
                    rect(b.x + 31., b.y, 154., b.h),
                    &th.text(12.).middle().trim(),
                );
            }
        } else if capsule(
            ui,
            th,
            id("overview.new"),
            rect(r.x, r.y + 64., 193., 45.),
            &t("Start a conversation"),
            Tone::Plain,
        )
        .clicked
        {
            open = true;
        }
        for (i, &(icon, label)) in IDEAS
            .iter()
            .skip(if cx.settings.ai_tools { 2 } else { 4 })
            .take(2)
            .enumerate()
        {
            let b = rect(r.x + 203., r.y + 64. + 50. * i as f32, 193., 45.);
            if row_button(ui, th, id("overview.idea") + i as u64, b).clicked {
                self.prompt = t(label);
                ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                open = true;
            }
            ui.cv.text(
                icon,
                rect(b.x, b.y, 26., b.h),
                &TextStyle::icon(14., th.accent),
            );
            ui.cv.text(
                &t(label),
                rect(b.x + 29., b.y, 162., b.h),
                &th.text(12.).middle().trim(),
            );
        }
        open
    }
}
