//! Shrink the welcome face into the first reply without animating scroll geometry.
use super::*;
use pixo_ui::Point;

pub(super) struct Arrival {
    start: Point,
    scale: f32,
    time: f64,
    frame: u64,
    launched: Option<f64>,
    destination: Option<Rect>,
}

fn travel(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (6. - t * (8. - 3. * t))
}

impl Reactions {
    pub(crate) fn arriving(&self) -> bool {
        self.arrival.is_some()
    }

    pub(crate) fn remember_hero(&mut self, ui: &Ui, r: Rect, center: Point, scale: f32) {
        self.arrival = Some(Arrival {
            // Anchor to the dock. The composer above may shrink by several
            // lines when a long prompt is submitted.
            start: pt(center.x - r.x, center.y - r.bottom()),
            scale,
            time: ui.st.time,
            frame: ui.st.frame,
            launched: None,
            destination: None,
        });
    }

    pub(crate) fn docking(&mut self, ui: &Ui, dot: Rect) -> bool {
        let Some(a) = &mut self.arrival else {
            return false;
        };
        if ui.st.reduce_motion
            || self.profile.movement == 0
            || self.profile.expression == 0
            || self.chat.is_none_or(|c| c.intensity == 0.)
            || ui.st.frame.saturating_sub(a.frame) > 2
            || ui.st.time - a.launched.unwrap_or(a.time) >= 0.32
        {
            self.arrival = None;
            return false;
        }
        a.launched.get_or_insert(ui.st.time);
        a.frame = ui.st.frame;
        a.destination = Some(ui.to_window(dot));
        true
    }

    pub(crate) fn arrive(&mut self, ui: &mut Ui, th: &Theme, r: Rect, hat: &str) {
        let Some(a) = &mut self.arrival else { return };
        let Some(dot) = a.destination.take() else {
            // Long prompts may scroll into view only on the second frame.
            if a.launched.is_some() || ui.st.frame.saturating_sub(a.frame) > 1 {
                self.arrival = None;
            }
            return;
        };
        let panel = ui.to_window(r);
        if panel.w <= 0. || panel.h <= 0. {
            self.arrival = None;
            return;
        }
        let u = travel(((ui.st.time - a.launched.unwrap_or(ui.st.time)) / 0.32) as f32);
        let x = (dot.cx() - panel.x) * r.w / panel.w;
        let y = (dot.cy() - panel.bottom()) * r.h / panel.h;
        let center = pt(
            r.x + a.start.x + (x - a.start.x) * u,
            r.bottom() + a.start.y + (y - a.start.y) * u - 28. * u * (1. - u),
        );
        let zoom = 1. + (a.scale - 1.) * (1. - u).powi(2);
        ui.push_clip(r);
        ui.push_zoom(zoom, center);
        let height = 24. + 22. * (1. - u);
        let slot = rect(center.x - 21., center.y - height / 2., 42., height);
        draw(ui, th, slot, false, 0., hat, self);
        ui.pop();
        ui.pop();
        ui.animate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn travel_is_monotonic_and_hands_back_to_the_avatar() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(420, 270, 1.).unwrap();
        let th = Theme::for_key("neon", 10);
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let mut face = Reactions::default();
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_expression = 100;
        face.configure_chat(&settings);
        let body = rect(10., 12., 400., 235.);
        let mut last = 0.;
        for i in 0..7 {
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, i as f64 * 0.075);
            if i == 0 {
                face.remember_hero(&ui, body, body.center(), 3.);
            } else {
                ui.push_offset(0., -15.);
                let flying = face.docking(&ui, rect(14., 95., 22., 22.));
                ui.pop();
                assert_eq!(flying, i <= 5);
                let u = travel((i as f32 - 1.) * 0.075 / 0.32);
                assert!((last..=1.).contains(&u));
                last = u;
                face.arrive(&mut ui, &th, body, "none");
            }
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
        assert!(face.arrival.is_none());
        state.reduce_motion = true;
        let ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, 1.);
        face.remember_hero(&ui, body, body.center(), 3.);
        assert!(!face.docking(&ui, body));
        off.end(&gfx, ui.end()).unwrap();
    }
}
