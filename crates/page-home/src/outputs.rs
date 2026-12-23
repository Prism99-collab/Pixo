//! The sound picker: the button at the end of the volume slider opens it over the cards. Three tabs: speakers and
//! headphones, microphones, and a mini mixer (every app making sound gets its own volume; its icon mutes it).

use pixo_core::loc::t;
use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{accent_fill, row_button, slider, sys, Cx, SliderLook};
use pixo_ui::{id, mix, rect, rgb, stop, Color, Cursor, Paint, Rect, Stroke, TextStyle, Ui};

use crate::{words, HomePage};

/// The mixer's order: playing now first, then the rest by name; Windows' system sounds last.
pub(crate) fn mixer_order(apps: &[pixo_audio::App]) -> Vec<String> {
    let mut v: Vec<&pixo_audio::App> = apps.iter().collect();
    v.sort_by(|a, b| a.is_system.cmp(&b.is_system).then(b.active.cmp(&a.active)).then(a.key.to_lowercase().cmp(&b.key.to_lowercase())));
    v.into_iter().map(|a| a.key.clone()).collect()
}

/// The same apps, whatever their order? (An app that starts or stops making sound must not reshuffle the list
/// under the pointer: the order is only set when the list is built.)
pub(crate) fn same_apps(order: &[String], apps: &[pixo_audio::App]) -> bool {
    order.len() == apps.len() && apps.iter().all(|a| order.contains(&a.key))
}

impl HomePage {
    /// Draws the picker over `area` (the cards and the toggles: 396 × 140). Returns how present it is, 0..1.
    pub(crate) fn draw_outputs(&mut self, ui: &mut Ui, cx: &mut Cx, area: Rect) -> f32 {
        let alpha = ui.tween(id("home.out.a"), if self.dev_open { 1.0 } else { 0.0 }, if self.dev_open { 0.16 } else { 0.12 }, pixo_ui::Ease::OutCubic);
        if alpha <= 0.004 {
            return 0.0;
        }
        let th = cx.th;
        let neon = th.is_neon();
        let now = ui.st.time;
        // the sound panel's colour: the theme's accent (a white accent reads as soft silver)
        let acc = if neon {
            NEON_CYAN
        } else if th.accent.luma() > 0.96 {
            rgb(0xC8C8D0)
        } else {
            th.accent
        };
        if self.dev_open && ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            self.dev_open = false;
        }
        ui.push_alpha(alpha);
        ui.push_disabled(!self.dev_open);
        let back = area.margin(-8.0, -4.0, -8.0, -2.0);
        ui.solid(id("home.out"), back);
        if neon {
            // a chamfered plate in the panel's own body, a cyan rim, a yellow tick on the cut corner
            let (w, h, c) = (back.w, back.h, 12.0);
            let plate = format!("M{c},0.5 L{},0.5 L{},{} L{},{} L0.5,{} L0.5,{c} Z", w - 0.5, w - 0.5, h - c, w - c, h - 0.5, h - 0.5);
            ui.cv.fill_path(&plate, back.pos(), 1.0, rgb(0x03080C));
            ui.cv.push_clip(back);
            ui.cv.fill_path(&plate, back.pos(), 1.0, &th.body);
            ui.cv.pop();
            ui.cv.stroke_path(&plate, back.pos(), 1.0, NEON_CYAN.a(0.44), &Stroke::new(1.0));
            ui.cv.stroke_path(&format!("M1.5,{} L1.5,{c} L{c},1.5 L{},1.5", c + 6.0, c + 22.0), back.pos(), 1.0, NEON_YELLOW, &Stroke::new(2.0));
        } else {
            // glass in the panel's colour: a breath of the accent at the top fading to clear, a light edge
            let rad = th.radius(14.0);
            ui.cv.fill_rrect(back, rad, Paint::vertical(&[stop(0.0, acc.a(0.165)), stop(1.0, th.ink.a(0.047))]));
            ui.cv.stroke_rrect(back, rad, th.ink.a(0.14), 1.0);
        }

        // ── the tabs
        let tabs = [("\u{E7F5}", "Output"), ("\u{E720}", "Input"), ("\u{E9E9}", "Apps")];
        let mut x = area.x + 6.0;
        let strip = rect(x, area.y + 2., area.w - 12., 24.);
        let wheel = pixo_kit::wheel_selection(ui, id("home.out.tabs"), strip, tabs.len(), self.dev_tab as usize);
        let tabs_motion = pixo_kit::TabStrip::new(th, id("home.out.tabs"), strip, self.dev_tab as usize);
        for (i, (glyph, name)) in tabs.iter().enumerate() {
            let label = t(name);
            let st = th.text(11.5).middle();
            let w = (ui.cv.measure(&label, &st, f32::INFINITY).w + 24.0 + 18.0).ceil();
            let r = rect(x, area.y + 2.0, w, 24.0);
            let on = self.dev_tab == i as u8;
            let resp = ui.interact(mix(id("home.out.tab"), i as u64), r);
            if resp.hovered { ui.cursor(pixo_ui::Cursor::Hand); }
            let tint = pixo_kit::tab_tint(th, i);
            tabs_motion.draw(ui, i, r, tint, if resp.hovered { 1. } else { 0. });
            let ink = if on { th.ink } else { th.ink.mix(tint, 0.3) };
            ui.cv.text(glyph, rect(r.x + 12.0, r.y, 12.0, 24.0), &TextStyle::icon(12.0, ink));
            ui.cv.text(&label, rect(r.x + 30.0, r.y, w - 36.0, 24.0), &if on { st.semibold().color(ink) } else { st.color(ink) });
            if (resp.clicked || wheel == Some(i)) && !on {
                self.dev_tab = i as u8;
                ui.animate();
                self.mix_order.clear();
                ui.st.scroll(id("home.out.scroll")).jump(0.0);
                pixo_sound::play("Tap");
            }
            x += w + 4.0;
        }

        // ── the list (a soft bottom edge: a longer list reads as "scroll for more")
        let view = rect(area.x, area.y + 28.0, area.w, area.h - 28.0);
        let sid = id("home.out.scroll");
        ui.cv.push_fade(view, &Paint::vertical(&[stop(0.0, Color::WHITE), stop(0.8, Color::WHITE), stop(1.0, Color::WHITE.a(0.0))]));
        ui.pushed_canvas();
        let o = ui.scroll_begin(sid, view);
        let mut y = o.y;
        let audio = self.s.audio.clone();
        if self.dev_tab < 2 {
            let input = self.dev_tab == 1;
            let list = if input { &audio.inputs } else { &audio.outputs };
            if list.is_empty() {
                ui.cv.text(&t(if input { "No microphone found" } else { "No sound output found" }), rect(o.x + 8.0, y + 32.0, view.w - 16.0, 18.0), &th.text_dim(12.0).center());
                y += 60.0;
            }
            let lit = if neon { th.c(sys::BLUE) } else { acc.mix(Color::WHITE, 0.35) };
            for (i, d) in list.iter().enumerate() {
                let r = rect(o.x, y, view.w, 34.0);
                if d.is_default && !neon {
                    // the one in use: a soft capsule in the accent behind the whole row
                    let on = r.inset_xy(1.0, 1.0);
                    ui.cv.fill_rrect(on, th.radius(9.0), acc.a(0.125));
                    ui.cv.stroke_rrect(on, th.radius(9.0), acc.a(0.27), 1.0);
                }
                let resp = row_button(ui, th, mix(id("home.out.dev"), i as u64), r);
                let glyph = match (input, d.is_headphones) {
                    (true, true) => "\u{E95B}",
                    (true, false) => "\u{E720}",
                    (false, true) => "\u{E7F6}",
                    (false, false) => "\u{E7F5}",
                };
                ui.cv.text(glyph, rect(r.x + 8.0, r.y, 18.0, 34.0), &TextStyle::icon(14.0, if d.is_default { lit } else { th.ink }));
                let mut st = th.text(12.5).middle().trim();
                st = if d.is_default { st.semibold() } else { st.color(th.ink.fade(0.78)) };
                ui.cv.text(&words::short_device(&d.name, 60), rect(r.x + 34.0, r.y, r.w - 34.0 - 30.0, 34.0), &st);
                if d.is_default {
                    ui.cv.text("\u{E73E}", rect(r.right() - 26.0, r.y, 16.0, 34.0), &TextStyle::icon(12.0, lit));
                }
                ui.tip(&resp, r, &d.name);
                if resp.clicked {
                    if let Some(s) = &self.svc {
                        s.audio.set_default_device(&d.id);
                    }
                    self.dev_open = false;
                    pixo_sound::play("Pick");
                }
                y += 36.0;
            }
        } else {
            if self.mix_order.is_empty() || !same_apps(&self.mix_order, &audio.apps) && self.mix_drag.is_none() {
                self.mix_order = mixer_order(&audio.apps);
            }
            if audio.apps.is_empty() {
                ui.cv.text(&t("No app is making sound right now"), rect(o.x + 8.0, y + 32.0, view.w - 16.0, 18.0), &th.text_dim(12.0).center());
                y += 60.0;
            }
            let mut dragging = None;
            for (i, key) in self.mix_order.clone().iter().enumerate() {
                let Some(a) = audio.apps.iter().find(|a| &a.key == key) else { continue };
                let r = rect(o.x + 4.0, y, view.w - 10.0, 34.0);
                let rid = mix(id("home.out.app"), i as u64);
                // what the hand set stands until Windows says the same
                let touched = self.mix_touch.get(key).filter(|t| now - t.2 < 0.9).copied();
                let (mut vol, muted) = match touched {
                    Some((v, m, _)) => (v, m),
                    None => (a.volume, a.muted),
                };
                // the app's icon doubles as its mute button
                let icon = rect(r.x, r.cy() - 11.0, 22.0, 22.0);
                let ir = ui.interact(mix(rid, 1), rect(r.x - 2.0, r.y, 28.0, 34.0));
                if ir.hovered {
                    ui.cursor(Cursor::Hand);
                }
                ui.cv.push_alpha(if muted { 0.45 } else { 1.0 });
                pixo_kit::fill_shape(ui, th, icon, th.radius(6.0), &th.tile);
                ui.cv.text(if a.is_system { "\u{E7F5}" } else { "\u{E8D6}" }, icon, &TextStyle::icon(11.0, th.dim));
                ui.cv.pop();
                if muted {
                    let m = rect(icon.right() - 9.0, icon.bottom() - 9.0, 13.0, 13.0);
                    ui.cv.fill_rrect(m, if neon { 0.0 } else { 3.0 }, th.c(sys::RED));
                    ui.cv.text("\u{E74F}", m, &TextStyle::icon(9.0, Color::WHITE));
                }
                ui.tip(&ir, icon, &t("Mute or unmute"));
                let name = if a.is_system {
                    t("System sounds")
                } else if !a.name.is_empty() {
                    a.name.clone()
                } else {
                    a.path.as_deref().map(words::app_from_path).unwrap_or_else(|| t("App"))
                };
                let nr = rect(r.x + 32.0, r.y, 102.0, 34.0);
                let nresp = ui.interact(mix(rid, 2), nr);
                ui.cv.text(&name, nr, &th.text(12.0).color(if a.active || a.is_system { th.ink } else { th.dim }).middle().trim());
                ui.tip(&nresp, nr, &name);
                let sr = rect(r.x + 142.0, r.y + 3.0, r.w - 142.0 - 34.0, 28.0);
                ui.cv.push_alpha(if muted { 0.45 } else { 1.0 });
                let s = slider(ui, th, mix(rid, 3), sr, &mut vol, &accent_fill(th), SliderLook::Pill, false);
                ui.cv.pop();
                ui.cv.text(&format!("{}", (vol * 100.0).round() as i32), rect(r.right() - 34.0, r.y, 34.0, 34.0), &th.text_dim(12.0).medium().tabular().middle().right());
                if s.dragging {
                    dragging = Some(key.clone());
                }
                if s.changed {
                    // dragging up unmutes
                    let m = muted && vol <= 0.0;
                    self.mix_touch.insert(key.clone(), (vol, m, now));
                    if let Some(svc) = &self.svc {
                        svc.audio.set_app_volume(key, vol);
                        if muted && !m {
                            svc.audio.set_app_muted(key, false);
                        }
                    }
                }
                if ir.clicked {
                    self.mix_touch.insert(key.clone(), (vol, !muted, now));
                    if let Some(svc) = &self.svc {
                        svc.audio.set_app_muted(key, !muted);
                    }
                    pixo_sound::play(if muted { "On" } else { "Hush" });
                }
                y += 34.0;
            }
            self.mix_drag = dragging;
        }
        ui.scroll_end(sid, view, y - o.y + 14.0, &Paint::Solid(th.ink.a(0.3)));
        ui.pop();
        ui.pop();
        ui.pop();
        alpha
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_audio::App;

    fn app(key: &str, active: bool, system: bool) -> App {
        App { key: key.into(), active, is_system: system, ..Default::default() }
    }

    #[test]
    fn playing_first_system_last() {
        let apps = [app("system", true, true), app("zed", false, false), app("Spotify", true, false), app("chrome", true, false), app("Arc", false, false)];
        assert_eq!(mixer_order(&apps), ["chrome", "Spotify", "Arc", "zed", "system"]);
    }

    #[test]
    fn the_list_is_only_rebuilt_when_its_apps_change() {
        let apps = [app("a", true, false), app("b", false, false)];
        let order = mixer_order(&apps);
        let flipped = [app("a", false, false), app("b", true, false)];
        assert!(same_apps(&order, &flipped), "an app starting to play doesn't reshuffle");
        assert!(!same_apps(&order, &[app("a", true, false)]));
        assert!(!same_apps(&order, &[app("a", true, false), app("c", true, false)]));
    }
}
