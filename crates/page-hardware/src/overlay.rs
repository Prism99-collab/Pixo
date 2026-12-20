use super::*;
use pixo_kit::{capsule, switch_row, Tone};

impl HardwarePage {
    pub(super) fn overlay(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let s = &mut *cx.settings;
        let mut dirty = false;
        for (i, (label, value)) in [
            ("FPS in games", &mut s.game_stats),
            ("CPU usage", &mut s.fps_cpu),
            ("GPU usage", &mut s.fps_gpu),
            ("System temperature", &mut s.fps_cpu_temp),
            ("GPU temperature", &mut s.fps_gpu_temp),
            ("RAM usage", &mut s.fps_ram),
            ("Internet ping", &mut s.fps_ping),
        ]
        .into_iter()
        .enumerate()
        {
            let row = if i == 0 {
                rect(r.x, r.y, r.w, 36.)
            } else {
                let w = (r.w - 12.) / 2.;
                rect(r.x + ((i-1)%2) as f32 * (w+12.), r.y + 39. + ((i-1)/2) as f32 * 40., w, 36.)
            };
            let hit = pixo_kit::row_button(ui, th, mix(id("hw.overlay.label"), i as u64), rect(row.x, row.y, row.w-40., row.h));
            ui.tip(&hit, row, &t(label));
            if switch_row(
                ui,
                th,
                mix(id("hw.overlay"), i as u64),
                row,
                &t(label),
                "",
                *value,
            ) || hit.clicked {
                *value = !*value;
                dirty = true;
            }
        }
        let y = r.y + 171.;
        ui.cv.text(
            &format!("{}   {:.0}%", t("Scale"), s.fps_scale * 100.),
            rect(r.x, y, 102., 26.),
            &th.text(12.).middle(),
        );
        let colors = rect(r.x + 104., y, 130., 26.);
        if capsule(ui, th, id("hw.overlay.colors"), colors, "", Tone::Plain).clicked && cx.current {
            cx.cmds.push(Cmd::OpenPrefs("Game overlay".into()));
        }
        for (i, value) in [&s.fps_color, &s.fps_cpu_color, &s.fps_gpu_color].iter().enumerate() {
            let color = value.as_deref().and_then(pixo_ui::Color::parse).unwrap_or(if i == 0 {th.fps} else {th.ink});
            let point = pixo_ui::pt(colors.x + 12. + i as f32 * 11., colors.cy());
            ui.cv.fill_circle(point, 5., th.ink.a(0.24));
            ui.cv.fill_circle(point, 4., color);
        }
        ui.cv.text(&t("Colors & preview"), rect(colors.x + 43., y, colors.w - 46., 26.),
            &th.text(11.).middle().trim());
        for (i, (label, delta)) in [("−", -0.05), ("+", 0.05)].into_iter().enumerate() {
            if capsule(
                ui,
                th,
                mix(id("hw.scale"), i as u64),
                rect(r.x + 242. + i as f32 * 48., y, 42., 26.),
                label,
                Tone::Plain,
            )
            .clicked
            {
                s.fps_scale = ((s.fps_scale + delta) * 20.).round().clamp(14., 32.) / 20.;
                dirty = true;
            }
        }
        if dirty {
            changed(cx);
        }
    }
}
