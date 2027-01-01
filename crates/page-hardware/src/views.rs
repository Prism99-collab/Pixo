//! The reading views: overview, CPU, GPU, memory, drives, network, battery.

use pixo_core::loc::{fmt as tf, t};
use pixo_hw::{Battery, DriveKind, Gpu};
use pixo_kit::{capsule, capsule_width, Cmd, Cx, Theme, Tone};
use pixo_ui::{id, mix, pt, rect, Color, Cursor, Rect, Ui};

use crate::draw::{fact, grid, inspect, meter, pal, readout, severity, trace, well, Pal, Series, Trace};
use crate::fmt::{self, heat_level, load_level, Level, DASH};
use crate::{head, HardwarePage, View};

/// A warning's line, when that warning is on (drawn on the trace and the scales).
fn line(cx: &Cx, on: bool, value: f64) -> Option<f32> {
    (cx.settings.strain_warnings && on).then_some(value as f32)
}

fn fahrenheit(cx: &Cx) -> bool {
    cx.settings.temp_unit == "f"
}

/// A chart on its plate: one filled trace.
fn chart(ui: &mut Ui, th: &Theme, r: Rect, s: &Series, footer: Option<Rect>, color: Color, limit: Option<f32>, glide: f32) -> bool {
    grid(ui, th, r, color);
    let pick = trace(ui, r, &Trace { data: s, top: 100., color, fill: true, limit, glide, window_ms: None, thresholds: Some((75.,90.)), dashed: false });
    let Some(pick) = pick else { return false };
    let value = pick.value.map_or_else(|| DASH.into(), |v| format!("{v:.1}%"));
    if let Some(row) = footer {
        pick.footer(ui, th, r, row, &value);
    } else {
        pick.bubble(ui, th, r, &value);
    }
    true
}

fn component_palette(th: &Theme, index: usize) -> Pal {
    let hue = crate::apps::metric(th, index);
    Pal { trace: hue, readout: hue, ..pal(th) }
}

/// The big reading of a detail view: the number, or a dash and why.
fn hero(ui: &mut Ui, th: &Theme, c: Rect, value: Option<String>, unit: &str, color: Color, under: &str, under_color: Color) {
    match value {
        Some(v) => _ = readout(ui, th, pt(c.x, c.y + 22.0), &v, unit, 34.0, color),
        None => _ = ui.cv.text_at(DASH, pt(c.x, c.y + 22.0), &th.number(34.0).color(th.faint)),
    }
    ui.cv.text(under, rect(c.x, c.y + 70.0, 102.0, 15.0), &th.text(11.0).color(under_color).tabular().trim());
}

/// The chart beside the hero.
fn hero_chart(c: Rect) -> Rect {
    rect(c.x + 110.0, c.y + 26.0, c.w - 110.0, 62.0)
}

/// A small caption inside a chart's top-left corner (its scale).
fn caption(ui: &mut Ui, th: &Theme, r: Rect, text: &str) {
    ui.cv.text(text, rect(r.x + 7.0, r.y + 4.0, r.w - 14.0, 12.0), &th.text_faint(9.0).tabular());
}

/// A labelled scale: name on the left, "3.1 of 8.0 GB" on the right, the bar under them.
fn scale_row(ui: &mut Ui, th: &Theme, p: &Pal, mid: pixo_ui::Id, r: Rect, label: &str, used: u64, total: u64) {
    let share = fmt::percent(used, total);
    let value = if total > 0 {
        format!("{} / {} GB", fmt::gb(used), fmt::gb(total))
    } else { DASH.into() };
    let value_w = ui.cv.text(&value, rect(r.x, r.y, r.w * 0.66, 14.).offset(r.w*0.34, 0.),
        &th.text(10.).tabular().right().trim().color(if total > 0 { th.ink } else { th.faint })).w;
    ui.cv.text(label, rect(r.x, r.y, (r.w-value_w-5.).max(1.), 14.), &th.text_dim(10.).trim());
    let hit = ui.interact(mix(mid, 17), r);
    if hit.hovered {
        let usage = if total > 0 { fmt::of_gb(used, total) } else { t("not reported") };
        ui.tip(&hit, r, &format!("{label} · {usage}"));
    }
    let lv = share.map_or(Level::Calm, load_level);
    meter(ui, th, mid, rect(r.x, r.y + 19.0, r.w, 4.0), share.map(|s| s / 100.0), p.level_fill(lv), None);
}

pub(crate) fn battery_state(b: &Battery) -> String {
    t(if b.full {
        "Fully charged"
    } else if b.charging {
        "Charging"
    } else if b.on_ac {
        "Plugged in"
    } else {
        "On battery"
    })
}

/// "Full in 48 min", "2 h 10 min left", or the state when Windows has no estimate.
pub(crate) fn battery_line(b: &Battery) -> String {
    let sane = |s: &u32| (60..360_000).contains(s);
    if let Some(s) = b.time_to_full_s.filter(|s| b.charging && sane(s)) {
        tf("Full in {0}", &[&fmt::duration(s as u64)])
    } else if let Some(s) = b.time_left_s.filter(|s| !b.on_ac && sane(s)) {
        tf("{0} left", &[&fmt::duration(s as u64)])
    } else {
        battery_state(b)
    }
}

/// The battery's watts, signed: "+45.2" going in, "−14.2" going out. `None` under half a watt.
pub(crate) fn battery_watts(b: &Battery) -> Option<String> {
    let w = b.rate_w.filter(|w| w.abs() >= 0.5)?;
    Some(format!("{}{:.1}", if w > 0.0 { "+" } else { "−" }, w.abs()))
}

impl HardwarePage {
    pub(crate) fn overview(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p, glide, f) = (cx.th, pal(cx.th), self.glide(ui), fahrenheit(cx));
        let s = &self.snap;
        let st = &*cx.settings;
        let mut go = None;
        // Reserve a dedicated row so battery and thermal sensors cannot displace Apps.
        let apps_y = if st.hardware_apps_top { c.y } else { c.y + 158. };
        let app_rect = rect(c.x, apps_y, c.w, 45.);
        let app_hit = ui.interact(id("hw.ov.apps"), app_rect);
        if app_hit.hovered {
            ui.cursor(Cursor::Hand);
            pixo_kit::fill_shape(ui, th, app_rect, th.radius(6.), th.surface(0.06));
        }
        ui.cv.text(&format!("{}  ›", t("Apps")), rect(c.x, apps_y, 120., 16.), &th.text(11.).semibold().middle());
        crate::apps::headings(ui, th, rect(c.x, apps_y, c.w, 16.), self.apps.sort);
        if let Some(app) = self.apps.visible(1).first() {
            crate::apps::row(ui, th, &self.icons, app, rect(c.x, apps_y + 17., c.w, 27.), s.gpu_load().is_some(), self.apps.sort);
        } else {
            ui.cv.text(
                &t(if self.apps.ready { "No apps" } else { "Reading…" }),
                rect(c.x, apps_y + 18., c.w, 23.),
                &th.text_dim(11.).middle(),
            );
        }
        if app_hit.clicked {
            go = Some(View::Apps);
        }
        let c = rect(c.x, c.y + if st.hardware_apps_top { 50. } else { 0. }, c.w, 154.);
        // the three that matter, big
        struct Main<'a> {
            label: &'static str,
            side: Option<(String, Color)>,
            value: Option<f32>,
            detail: String,
            series: &'a Series,
            limit: Option<f32>,
            view: View,
        }
        let card = s.busiest_gpu();
        let mains = [
            Main {
                label: "CPU",
                side: None,
                value: s.cpu,
                detail: match s.cpu_mhz {
                    Some(m) => format!("{} GHz", fmt::ghz(m)),
                    None if self.chip.cores > 0 => tf("{0} cores", &[&self.chip.cores]),
                    None => String::new(),
                },
                series: &self.hist.cpu,
                limit: line(cx, st.strain_cpu, st.strain_cpu_line),
                view: View::Cpu,
            },
            Main {
                label: "GPU",
                side: card.and_then(|g| g.temp_c).map(|c| (fmt::deg(c, f), p.level_soft(heat_level(c, 78.0, 88.0)))),
                value: card.and_then(|g| g.load),
                detail: match card {
                    None if s.sensors_seq == 0 && self.monitor.is_some() => t("Reading…"),
                    None => t("Not reported"),
                    Some(g) if g.load.is_none() => t("Load not reported"),
                    Some(g) => g.short_name.clone(),
                },
                series: &self.hist.gpu,
                limit: line(cx, st.strain_gpu, st.strain_gpu_line),
                view: View::Gpu,
            },
            Main {
                label: "RAM",
                side: None,
                value: (s.memory.total > 0).then(|| s.memory.percent()),
                detail: if s.memory.total > 0 { fmt::of_gb(s.memory.used, s.memory.total) } else { String::new() },
                series: &self.hist.mem,
                limit: line(cx, st.strain_ram, st.strain_ram_line),
                view: View::Memory,
            },
        ];
        for (i, m) in mains.iter().enumerate() {
            let x = c.x + i as f32 * 116.0;
            let hit = rect(x - 6.0, c.y - 3.0, 112.0, 88.0);
            let resp = ui.interact(mix(id("hw.ov.main"), i as u64), hit);
            let hover = ui.feedback(mix(id("hw.ov.main.h"), i as u64), &resp, 0.78);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            if hover > 0.01 {
                pixo_kit::fill_shape(ui, th, hit, th.radius(10.0), th.ink.a(0.05 * hover));
            }
            let hue = crate::apps::metric(th, i);
            let plot = rect(x, c.y+26., 100., 42.);
            if resp.hovered && !ui.contains_mouse(plot) {
                let tip = match i {
                    0 => self.chip.cpu.clone(),
                    1 => card
                        .map(|g| {
                            if g.dedicated_total > 0 {
                                format!("{} · {} VRAM", g.name, fmt::of_gb(g.dedicated_used, g.dedicated_total))
                            } else {
                                g.name.clone()
                            }
                        })
                        .unwrap_or_default(),
                    _ if s.memory.total > 0 => format!("{} GB {}", fmt::gb(s.memory.available), t("available")),
                    _ => String::new(),
                };
                if !tip.is_empty() {
                    ui.tip(&resp, hit, &tip);
                }
            }
            ui.cv.text(m.label, rect(x, c.y, 38., 24.), &th.title(11.).middle());
            let value = m.value.map(|v| format!("{:.0}%", m.series.display(v, glide))).unwrap_or_else(|| DASH.into());
            let ink = m.value.map_or(th.faint, |v| severity(hue, v, 75., 90.));
            ui.cv.text(&value, rect(x+34., c.y, 66., 24.), &th.number(19.).right().middle().color(ink));
            let footer = rect(x, c.y+69., 100., 15.);
            if !chart(ui, th, plot, m.series, Some(footer), hue, m.limit, glide) {
                let mut w = 100.;
                if let Some((text, color)) = &m.side {
                    w -= ui.cv.text(text, footer, &th.text(10.5).tabular().middle().right().color(*color)).w + 3.;
                }
                ui.cv.text(&m.detail, rect(x, c.y+69., w, 15.), &th.text_dim(10.5).tabular().middle().trim());
            }
            if resp.clicked {
                go = Some(m.view);
            }
        }
        ui.cv.fill_rect(rect(c.x, c.y+87., c.w, 1.), th.line);
        for i in 0..3 {
            let x = c.x + i as f32 * 116.;
            let y = c.y+91.;
            let hit = rect(x-6., y-2., 112., 66.);
            let resp = ui.interact(mix(id("hw.ov.cell"), i), hit);
            let hover = ui.feedback(mix(id("hw.ov.cell.h"), i), &resp, 0.78);
            if resp.hovered { ui.cursor(Cursor::Hand); }
            if hover > 0.01 {
                pixo_kit::fill_shape(ui, th, hit, th.radius(8.), th.ink.a(0.05 * hover));
            }
            let header = rect(x, y, 100., 16.);
            let plot = rect(x, y+19., 100., 26.);
            let footer = rect(x, y+47., 100., 16.);
            let label = th.text_dim(10.5).middle().trim();
            let num = th.number(12.).middle().right().trim();
            let view = if i == 0 {
                let net = &s.net;
                if let Some(a) = net.adapter.as_ref().filter(|_| net.ready && net.online) {
                    let down = crate::apps::metric(th, 2);
                    let up = crate::apps::metric(th, 1);
                    let top = 1024_f32.max(self.hist.down.peak_in(60000).max(self.hist.up.peak_in(60000))*1.1);
                    grid(ui, th, plot, down);
                    let picks = [(&self.hist.down,down,false),(&self.hist.up,up,true)].map(|(data,color,dashed)| {
                        trace(ui, plot, &Trace { data, top, color, fill: !dashed, limit: None, glide,
                            window_ms: Some(60000), thresholds: None, dashed })
                    });
                    if !inspect::network(ui, th, plot, picks, Some([header,footer])) {
                        let ping = s.ping.ms.map(|v| format!("{v} ms")).unwrap_or_default();
                        let w = ui.cv.text(&ping, header, &th.text_dim(10.).middle().right()).w;
                        ui.cv.text(&a.name, rect(x,y,96.-w,16.), &label);
                        let rate = fmt::speed_text(self.hist.down.display(net.down_bps as f32,glide) as f64);
                        ui.cv.text(&format!("↓ {rate}"), footer, &th.number(11.).middle().color(down).trim());
                        if resp.hovered { ui.tip(&resp, hit, &format!("↓ {rate}   ↑ {}",fmt::speed_text(net.up_bps))); }
                    }
                } else {
                    ui.cv.text(&t("Network"), header, &label);
                    ui.cv.text(&t(if net.ready { "Offline" } else if self.monitor.is_none() { "Not reported" } else { "Reading…" }), plot, &label);
                }
                View::Network
            } else if i == 1 {
                let (name, pct, detail, ink, target) = if let Some(b) = &s.battery {
                    let color = if b.percent.is_some_and(|v| v <= 20) && !b.on_ac { p.hot } else { p.good };
                    if resp.hovered && !ui.contains_mouse(plot) {
                        if let Some(h) = b.health_pct { ui.tip(&resp, hit, &format!("{}  {h:.0}%",t("Health"))); }
                    }
                    let info = if resp.hovered && ui.contains_mouse(plot) {
                        battery_watts(b).map(|w| format!("{w} W"))
                            .or_else(|| b.health_pct.map(|h| format!("{}  {h:.0}%",t("Health"))))
                    } else { None };
                    (t("Battery"), b.percent.map(f32::from), info.unwrap_or_else(|| battery_line(b)), color, View::Battery)
                } else if let Some(d) = s.drives.iter().filter(|d| d.total>0).max_by_key(|d| u128::from(d.used()) * 10000 / u128::from(d.total)) {
                    let used = d.used() as f32 / d.total as f32 * 100.;
                    let detail = if resp.hovered && ui.contains_mouse(plot) {
                        tf("{0} free", &[&fmt::bytes_text(d.free as f64)])
                    } else { fmt::of_gb(d.used(),d.total) };
                    (d.name.clone(), Some(used), detail, severity(crate::apps::metric(th,3), used,80.,90.),View::Drives)
                } else {
                    (t("Drives"), None, t(if s.drives_ready || self.monitor.is_none() { "Not reported" } else { "Reading…" }), th.dim, View::Drives)
                };
                ui.cv.text(&name, rect(x,y,56.,16.), &label);
                ui.cv.text(&pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| DASH.into()),header,&num.color(ink));
                meter(ui, th, id("hw.ov.capacity"), rect(x,y+29.,100.,7.),pct.map(|v| v/100.),ink,None);
                ui.cv.text(&detail,footer,&label);
                target
            } else {
                if let Some(z) = &s.thermal_zone {
                    let ink = crate::apps::metric(th,3);
                    ui.cv.text(&t("System"),rect(x,y,53.,16.),&label);
                    ui.cv.text(&fmt::deg_unit(z.celsius,f),header,&num.color(severity(ink,z.celsius,80.,92.)));
                    grid(ui, th, plot, ink);
                    let pick = trace(ui,plot,&Trace { data:&self.hist.thermal, top:110.,color:ink,fill:true,limit:None,glide,
                        window_ms:None,thresholds:Some((80.,92.)),dashed:false });
                    if let Some(pick) = pick {
                        pick.footer(ui, th, plot, footer, &pick.value.map_or_else(|| DASH.into(), |v| fmt::deg_unit(v, f)));
                    } else {
                        ui.cv.text(&t("Thermal zone"),footer,&label);
                        ui.tip(&resp, hit, &t("Thermal zone, not the CPU's own"));
                    }
                } else {
                    ui.cv.text(&t("Uptime"),header,&label);
                    let duration = if s.uptime_s > 0 { fmt::duration(s.uptime_s) } else { DASH.into() };
                    ui.cv.text(&duration,plot,&th.number(14.).middle().trim());
                    ui.tip(&resp, hit, &t("Since Windows started"));
                }
                View::Cpu
            };
            if resp.clicked { go = Some(view); }
        }
        if let Some(v) = go {
            self.go(ui, v);
        }
    }

    pub(crate) fn cpu(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p, glide, f) = (cx.th, component_palette(cx.th, 0), self.glide(ui), fahrenheit(cx));
        let s = &self.snap;
        let chip = &self.chip;
        let name = if chip.cpu_short.is_empty() { t("Processor") } else { chip.cpu_short.clone() };
        let facts = if chip.cores > 0 { format!("{} · {}", tf("{0} cores", &[&chip.cores]), tf("{0} threads", &[&chip.threads])) } else { String::new() };
        head(ui, th, c, &name, &facts);
        let clock = s.cpu_mhz.map(|m| format!("{} GHz", fmt::ghz(m))).unwrap_or_default();
        hero(ui, th, c, s.cpu.map(|v| format!("{:.0}", self.hist.cpu.display(v, glide))), "%", p.level(s.cpu.map_or(Level::Calm, load_level)), &clock, th.dim);
        if chip.base_mhz > 0 && s.cpu_mhz.is_some() {
            ui.cv.text(&tf("base {0} GHz", &[&fmt::ghz(chip.base_mhz as f32)]), rect(c.x, c.y + 85.0, 102.0, 13.0), &th.text_faint(10.0).tabular().trim());
        }
        let limit = line(cx, cx.settings.strain_cpu, cx.settings.strain_cpu_line);
        chart(ui, th, hero_chart(c), &self.hist.cpu, None, crate::apps::metric(th, 0), limit, glide);

        ui.cv.text(&t("Logical processors"), rect(c.x, c.y + 106.0, 126.0, 14.0), &th.text_dim(10.5).trim());
        let mut side = Vec::new();
        if let Some(z) = &s.thermal_zone {
            side.push(format!("{} {}", t("System"), fmt::deg_unit(z.celsius, f)));
        }
        if s.uptime_s > 0 {
            side.push(tf("up {0}", &[&fmt::duration(s.uptime_s)]));
        }
        ui.cv.text(&side.join("  ·  "), rect(c.x + 130.0, c.y + 106.0, c.w - 130.0, 14.0), &th.text_faint(10.5).tabular().right().trim());

        let area = rect(c.x, c.y + 126.0, c.w, 78.0);
        let n = s.cores.len();
        if n == 0 {
            ui.cv.text(&t(if s.cpu.is_none() && self.monitor.is_some() { "Reading…" } else { "Not reported" }), area, &th.text_faint(11.0).center().middle());
            return;
        }
        let rows = if n > 32 { 2 } else { 1 };
        let per_row = n.div_ceil(rows);
        let labels = rows == 1 && per_row <= 16;
        let row_h = (area.h - if labels { 13.0 } else { 0.0 } - (rows as f32 - 1.0) * 4.0) / rows as f32;
        let cell = area.w / per_row as f32;
        let gap = if cell > 12.0 { 5.0 } else if cell > 6.0 { 2.0 } else { 1.0 };
        let bar_w = (cell - gap).max(cell * 0.6).min(21.);
        for (i, v) in s.cores.iter().enumerate() {
            let (row, col) = (i / per_row, i % per_row);
            let b = rect((area.x + col as f32 * cell + (cell - bar_w) / 2.0).round(), area.y + row as f32 * (row_h + 4.0), bar_w, row_h);
            let load = if v.is_finite() { (v / 100.).clamp(0., 1.) } else { 0. };
            let k = ui.spring_fine(mix(id("hw.core"), i as u64), load, 0.26, 1.).clamp(0., 1.);
            let key = mix(id("hw.core.tip"), i as u64);
            let resp = ui.interact(key, rect(area.x + col as f32 * cell, b.y, cell, b.h));
            let hover = ui.feedback(key, &resp, 1.);
            let ink = crate::pistons::draw(ui, th, &p, b, k, hover);
            if labels {
                ui.cv.text(&(i + 1).to_string(), rect(b.x - 6.0, b.bottom() + 2.0, b.w + 12.0, 11.0), &th.text_dim(9.).color(th.dim.mix(ink, hover)).tabular().center());
            }
            if resp.hovered {
                let reading = if v.is_finite() { format!("{v:.0}%") } else { t("Not reported") };
                ui.tip(&resp, b, &format!("{} {} · {reading}", t("Processor"), i + 1));
            }
        }
    }

    pub(crate) fn gpu(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let th = cx.th;
        let gpus = &self.snap.gpus;
        if gpus.is_empty() {
            let (title, why) = if self.snap.sensors_seq == 0 && self.monitor.is_some() { ("Reading…", "") } else { ("GPU", "Not reported") };
            ui.cv.text(&t(title), rect(c.x, c.y + 78.0, c.w, 20.0), &th.title(14.0).center());
            ui.cv.text(&t(why), rect(c.x + 30.0, c.y + 102.0, c.w - 60.0, 32.0), &th.text_dim(11.0).center().wrap());
            return;
        }
        let two = gpus.iter().any(|g| g.discrete);
        let tag = |g: &Gpu| if !two { String::new() } else { t(if g.discrete { "Discrete" } else { "Integrated" }) };
        if gpus.len() == 1 {
            self.gpu_alone(ui, cx, c, &gpus[0], &tag(&gpus[0]));
            return;
        }
        const PITCH: f32 = 104.0;
        let sid = id("hw.gpu.scroll");
        let scrolls = gpus.len() > 2;
        let o = if scrolls { ui.scroll_begin(sid, c) } else { c.pos() };
        for (i, g) in gpus.iter().enumerate() {
            let r = rect(o.x, o.y + i as f32 * PITCH, c.w, 92.0);
            if i > 0 {
                ui.cv.fill_rect(rect(r.x, r.y - 7.0, r.w, 1.0), th.line);
            }
            self.gpu_block(ui, cx, r, g, &tag(g));
        }
        if scrolls {
            ui.scroll_end(sid, c, gpus.len() as f32 * PITCH - 12.0, &th.ink.a(0.3).into());
        }
    }

    fn gpu_temp_text(&self, th: &Theme, p: &Pal, g: &Gpu, f: bool) -> (String, Color) {
        match g.temp_c {
            Some(c) => (fmt::deg_unit(c, f), p.level_soft(heat_level(c, 78.0, 88.0))),
            None => (t("Temperature not reported"), th.faint),
        }
    }

    /// The only card: the whole view.
    fn gpu_alone(&self, ui: &mut Ui, cx: &mut Cx, c: Rect, g: &Gpu, tag: &str) {
        let (th, p, glide, f) = (cx.th, component_palette(cx.th, 1), self.glide(ui), fahrenheit(cx));
        let st = &*cx.settings;
        head(ui, th, c, if g.short_name.is_empty() { &g.name } else { &g.short_name }, tag);
        let lv = g.load.map_or(Level::Calm, load_level);
        let (temp, temp_color) = self.gpu_temp_text(th, &p, g, f);
        let under = if g.load.is_none() { t("Load not reported") } else if g.temp_c.is_some() { temp.clone() } else { String::new() };
        hero(ui, th, c, g.load.map(|v| format!("{:.0}", self.hist.cards.get(&g.luid).map_or(v, |(series, _)| series.display(v, glide)))), "%", p.level(lv), &under, if g.load.is_none() { th.faint } else { temp_color });
        let empty = (Series::default(), Series::default());
        let (load, heat) = self.hist.cards.get(&g.luid).unwrap_or(&empty);
        chart(ui, th, hero_chart(c), load, None, crate::apps::metric(th, 1), line(cx, st.strain_gpu, st.strain_gpu_line), glide);
        let w = (c.w - 16.0) / 2.0;
        scale_row(ui, th, &p, mix(id("hw.gpu.ded"), g.luid), rect(c.x, c.y + 106.0, w, 26.0), &t("Dedicated memory"), g.dedicated_used, g.dedicated_total);
        scale_row(ui, th, &p, mix(id("hw.gpu.shr"), g.luid), rect(c.x + w + 16.0, c.y + 106.0, w, 26.0), &t("Shared memory"), g.shared_used, g.shared_total);
        ui.cv.text(&t("Temperature"), rect(c.x, c.y + 146.0, 120.0, 14.0), &th.text_dim(10.5).trim());
        ui.cv.text(&temp, rect(c.x + 100.0, c.y + 146.0, c.w - 100.0, 14.0), &th.text(10.5).tabular().right().color(if g.temp_c.is_some() { temp_color.mix(th.ink, 0.35) } else { th.faint }));
        if g.temp_c.is_some() {
            let r = rect(c.x, c.y + 166.0, c.w, 38.0);
            let color = p.trace.mix(th.ink, 0.35);
            grid(ui, th, r, color);
            if let Some(pick) = trace(ui, r, &Trace { data: heat, top: 110.0, color, fill: true, limit: line(cx, st.strain_gpu_temp, st.strain_gpu_temp_line), glide, window_ms: None, thresholds: Some((78.,88.)), dashed: false }) {
                pick.bubble(ui, th, r, &pick.value.map_or_else(|| DASH.into(), |v| fmt::deg_unit(v, f)));
            }
        }
    }

    /// One card among several: a strip.
    fn gpu_block(&self, ui: &mut Ui, cx: &mut Cx, r: Rect, g: &Gpu, tag: &str) {
        let (th, p, glide, f) = (cx.th, component_palette(cx.th, 1), self.glide(ui), fahrenheit(cx));
        let st = &*cx.settings;
        let name = if g.short_name.is_empty() { &g.name } else { &g.short_name };
        let (temp, temp_color) = self.gpu_temp_text(th, &p, g, f);
        let temp = if g.temp_c.is_some() { temp } else { DASH.into() };
        ui.cv.text(name, rect(r.x, r.y, r.w-146., 16.), &th.title(12.5).middle().trim());
        ui.cv.text(tag, rect(r.right()-140., r.y, 78., 16.), &th.text_faint(10.5).middle().trim());
        ui.cv.text(&temp, rect(r.right()-60., r.y, 60., 16.), &th.text(10.5).tabular().right().middle().color(temp_color));
        let lv = g.load.map_or(Level::Calm, load_level);
        match g.load {
            Some(v) => _ = readout(ui, th, pt(r.x, r.y + 20.0), &format!("{:.0}", self.hist.cards.get(&g.luid).map_or(v, |(series, _)| series.display(v, glide))), "%", 28.0, p.level(lv)),
            None => {
                ui.cv.text_at(DASH, pt(r.x, r.y + 20.0), &th.number(28.0).color(th.faint));
                ui.cv.text(&t("Load not reported"), rect(r.x, r.y + 69.0, 110.0, 13.0), &th.text_faint(10.0).trim());
            }
        }
        let empty = (Series::default(), Series::default());
        let (load, _) = self.hist.cards.get(&g.luid).unwrap_or(&empty);
        chart(ui, th, rect(r.x + 84.0, r.y + 24.0, 112.0, 44.0), load, None, crate::apps::metric(th, 1), line(cx, st.strain_gpu, st.strain_gpu_line), glide);
        let m = rect(r.x + 212.0, r.y + 22.0, r.w - 212.0, 24.0);
        scale_row(ui, th, &p, mix(id("hw.gpu.ded"), g.luid), m, &t("Dedicated"), g.dedicated_used, g.dedicated_total);
        scale_row(ui, th, &p, mix(id("hw.gpu.shr"), g.luid), m.offset(0.0, 30.0), &t("Shared"), g.shared_used, g.shared_total);
    }

    pub(crate) fn memory(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p, glide) = (cx.th, component_palette(cx.th, 2), self.glide(ui));
        let m = &self.snap.memory;
        let known = m.total > 0;
        // GlobalMemoryStatusEx reports usable RAM, not installed DIMM capacity.
        let facts = m.cached.filter(|_| known).map(|n| format!("{}  {} GB", t("Cached"), fmt::gb(n))).unwrap_or_default();
        head(ui, th, c, &t("Memory"), &facts);
        let lv = if known { load_level(m.percent()) } else { Level::Calm };
        let under = if known { fmt::of_gb(m.used, m.total) } else { t("Reading…") };
        hero(ui, th, c, known.then(|| format!("{:.0}", self.hist.mem.display(m.percent(), glide))), "%", p.level(lv), &under, th.dim);
        chart(ui, th, hero_chart(c), &self.hist.mem, None, crate::apps::metric(th, 2), line(cx, cx.settings.strain_ram, cx.settings.strain_ram_line), glide);

        // what the memory holds: in use, kept as cache (given back the moment an app asks), free
        let bar = rect(c.x, c.y + 108.0, c.w, 8.0);
        let rad = if th.is_neon() { 1. } else { 4. };
        ui.cv.fill_rrect(bar, rad, th.track.a(th.track.a * 0.7));
        let total = m.total.max(1) as f32;
        let standby = m.standby.map(|c| c.min(m.available));
        let used_w = ui.spring_fine(id("hw.mem.used"), m.used as f32 / total, 0.32, 1.0).clamp(0.0, 1.0) * bar.w;
        let cache_w = ui.spring_fine(id("hw.mem.cache"), standby.unwrap_or(0) as f32 / total, 0.32, 1.0).clamp(0.0, 1.0) * bar.w;
        if known {
            // Two rounded segments avoid a separate Direct2D clipping layer.
            if used_w > 0. {
                ui.cv.fill_rrect(rect(bar.x, bar.y, used_w, bar.h), rad.min(used_w * 0.5), p.level_fill(lv));
            }
            let tail = cache_w.min(bar.w - used_w) - 1.;
            if tail > 0. {
                ui.cv.fill_rrect(rect(bar.x + used_w + 1., bar.y, tail, bar.h), rad.min(tail * 0.5), p.trace.a(0.38));
            }
        }
        let mut legend = vec![(t("In use"), m.used, p.level_fill(lv))];
        match standby {
            Some(k) => {
                legend.push((t("Standby"), k, p.trace.a(0.38)));
                legend.push((t("Free"), m.available - k, th.track));
            }
            None => legend.push((t("Available"), m.available, th.track)),
        }
        for (i, (name, bytes, color)) in legend.iter().enumerate() {
            let x = c.x + i as f32 * 116.0;
            ui.cv.fill_rrect(rect(x, c.y + 127.0, 6.0, 6.0), if th.is_neon() { 0.0 } else { 3.0 }, *color);
            ui.cv.text(name, rect(x + 11.0, c.y + 123.0, 89.0, 14.0), &th.text_dim(10.5).trim());
            let v = if known { format!("{} GB", fmt::gb(*bytes)) } else { DASH.into() };
            ui.cv.text(&v, rect(x + 11.0, c.y + 137.0, 89.0, 15.0), &th.text(11.5).tabular().medium());
        }
        if known {
            let area = rect(bar.x, bar.y - 5., bar.w, bar.h + 10.);
            if ui.contains_mouse(area) {
                let dx = ui.mouse().x - bar.x;
                let i = if dx < used_w { 0 } else if standby.is_some() && dx < used_w + cache_w { 1 } else { legend.len() - 1 };
                let (name, bytes, _) = &legend[i];
                let hit = ui.interact(mix(id("hw.mem.part"), i as u64), area);
                let usage = *bytes as f64 * 100. / m.total as f64;
                ui.tip(&hit, area, &format!("{name} · {usage:.1}% · {}", fmt::bytes_text(*bytes as f64)));
            }
        }
        let r = rect(c.x, c.y + 162.0, c.w, 26.0);
        scale_row(ui, th, &p, id("hw.mem.commit"), r, &t("Committed"), m.commit, m.commit_limit);
        ui.cv.text(&t("Promised to apps, in memory or in the page file"), rect(c.x, c.y + 190.0, c.w, 13.0), &th.text_faint(10.0).trim());
    }

    pub(crate) fn drives(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p) = (cx.th, pal(cx.th));
        let drives = &self.snap.drives;
        let (free, total) = drives.iter().fold((0u64, 0u64), |(f, t), d| (f + d.free, t + d.total));
        let facts = if total > 0 { tf("{0} free of {1}", &[&fmt::bytes_text(free as f64), &fmt::bytes_text(total as f64)]) } else { String::new() };
        head(ui, th, c, &t("Drives"), &facts);
        let view = rect(c.x, c.y + 24.0, c.w, c.h - 24.0);
        if drives.is_empty() {
            ui.cv.text(&t(if !self.snap.drives_ready && self.monitor.is_some() { "Reading…" } else { "No drive found" }), view, &th.text_faint(11.0).center().middle());
            return;
        }
        const PITCH: f32 = 36.0;
        let sid = id("hw.drives.scroll");
        let o = ui.scroll_begin(sid, view);
        for (i, d) in drives.iter().enumerate() {
            let r = rect(o.x, o.y + i as f32 * PITCH, view.w - 6.0, 30.0);
            let w = ui.cv.text(&d.name, rect(r.x, r.y, 40.0, 16.0), &th.text(12.0).semibold().middle()).w;
            let kind = match d.kind {
                DriveKind::Fixed => "",
                DriveKind::Removable => "Removable",
                DriveKind::Network => "Network",
                DriveKind::Optical => "Disc",
                DriveKind::RamDisk => "RAM disk",
            };
            let label = [d.label.as_str(), &t(kind)].iter().filter(|s| !s.is_empty()).map(|s| s.to_string()).collect::<Vec<_>>().join(" · ");
            ui.cv.text(&label, rect(r.x + w + 8.0, r.y, 138.0 - w, 16.0), &th.text_dim(11.0).middle().trim());
            let share = fmt::percent(d.used(), d.total);
            let text = if d.total > 0 { tf("{0} free", &[&fmt::bytes_text(d.free as f64)]) } else { t("Size not read") };
            ui.cv.text(&text, rect(r.x + 150.0, r.y, r.w - 150.0, 16.0), &th.text(10.5).tabular().right().middle().color(if d.total > 0 { th.ink } else { th.faint }));
            let lv = share.map_or(Level::Calm, |s| heat_level(s, 80.0, 90.0));
            meter(ui, th, mix(id("hw.drive"), i as u64), rect(r.x, r.y + 22.0, r.w - 86.0, 4.0), share.map(|s| s / 100.0), p.level_fill(lv), None);
            if d.total > 0 {
                let detail = match share {
                    Some(pct) if ui.contains_mouse(r) => format!("{pct:.1}%"),
                    _ => fmt::of_gb(d.used(), d.total),
                };
                ui.cv.text(&detail, rect(r.right() - 82.0, r.y + 17.0, 82.0, 14.0), &th.text_faint(10.0).tabular().right().middle().trim());
            }
        }
        ui.scroll_end(sid, view, drives.len() as f32 * PITCH - 6.0, &th.ink.a(0.3).into());
    }

    pub(crate) fn network(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p, glide) = (cx.th, pal(cx.th), self.glide(ui));
        let (net, ping) = (&self.snap.net, self.snap.ping);
        let reading = !net.ready && self.monitor.is_some();
        let live = net.online && net.adapter.is_some() && !reading;
        let title = net.adapter.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| t("Network"));
        let facts = if reading { t("Reading…") } else if !net.online { t("Offline") } else { net.adapter.as_ref().map(|a| a.description.clone()).unwrap_or_default() };
        head(ui, th, c, &title, &facts);
        let range = rect(c.right()-148., c.y+21., 148., 24.);
        if let Some(next) = pixo_kit::tab_segment(ui, th, id("hw.net.range"), range,
            &["30 s", "1 min", "5 min"], self.network_range) {
            self.network_range = next;
        }
        let window = [30_000, 60_000, 300_000][self.network_range];
        let down = crate::apps::metric(th, 2);
        let up = crate::apps::metric(th, 1);
        let series = [(&self.hist.down, net.down_bps, down, "↓"), (&self.hist.up, net.up_bps, up, "↑")];
        let peaks = series.map(|(data, _, _, _)| data.peak_in(window));
        let top = (peaks[0].max(peaks[1]) * 1.12).max(1024.);
        for (i, (data, value, color, arrow)) in series.into_iter().enumerate() {
            let slot = rect(c.x + i as f32 * 91., c.y+21., 90., 24.);
            let rate = if live { fmt::speed_text(data.display(value as f32, glide) as f64) } else { DASH.into() };
            ui.cv.text(&format!("{arrow} {rate}"), slot, &th.number(11.5).color(color).middle().trim());

        }
        let r = rect(c.x, c.y+50., c.w, 78.);
        grid(ui, th, r, down);
        if live {
            let picks = [0, 1].map(|i| {
                let (data, _, color, _) = series[i];
                trace(ui, r, &Trace { data, top, color, fill: i == 0, limit: None, glide,
                    window_ms: Some(window), thresholds: None, dashed: i == 1 })
            });
            inspect::network(ui, th, r, picks, None);
        } else {
            ui.cv.text(&facts, r, &th.text_dim(12.).middle().center().trim());
        }
        let cell = |i: usize| rect(c.x + i as f32 * 113., c.y + 133., 106., 38.);
        let ping_color = match ping.ms {
            Some(ms) if ms > 150 => p.hot,
            Some(ms) if ms > 80 => p.warm,
            _ => th.ink,
        };
        fact(ui, th, cell(0), "Ping", &ping.ms.filter(|_| live).map(|v| v.to_string()).unwrap_or_default(), "ms", "", ping_color);
        let stats = ui.interact(id("hw.net.ping.tip"), cell(0));
        if stats.hovered {
            let hint = ping.typical_ms.filter(|_| live).map(|v| tf("typically {0} ms", &[&v])).unwrap_or_else(|| t("No answer"));
            ui.tip(&stats, cell(0), &hint);
        }
        let jitter = ping.jitter_ms.filter(|_| live);
        fact(ui, th, cell(1), &t("Jitter"), &jitter.map(|v| v.to_string()).unwrap_or_default(), "ms", "", th.ink);
        let link = net.adapter.as_ref().filter(|_| live);
        let link_box = cell(2);
        let split = link.is_some_and(|a| a.rx_mbps != a.tx_mbps);
        let label = rect(link_box.x, link_box.y, link_box.w - if split { 31. } else { 0. }, 14.);
        ui.cv.text(&t("Link speed"), label, &th.text_dim(10.5).trim());
        let link_value = match link.map(|a| (a.rx_mbps,a.tx_mbps)) {
            Some((Some(rx), Some(tx))) if rx != tx => format!("↓{rx} ↑{tx}"),
            Some((Some(rx), Some(_))) => format!("{rx} Mbps"),
            Some((Some(rx), None)) => format!("↓{rx}"),
            Some((None, Some(tx))) => format!("↑{tx}"),
            _ => DASH.into(),
        };
        if split {
            ui.cv.text("Mbps", link_box, &th.text_dim(10.).right());
        }
        ui.cv.text(&link_value, rect(link_box.x, link_box.y+14., link_box.w, 22.),
            &th.number(if split { 12. } else { 15. }).middle().trim());

        // this PC's address is copied, never shown: it would end up in a stream or a screenshot
        if let Some(ip) = net.local_ip.as_ref().filter(|_| live) {
            let label = t("Copy this PC's address");
            let b = rect(c.x, c.y + 174.0, capsule_width(ui, th, &label).min(150.), 26.0);
            let resp = capsule(ui, th, id("hw.net.copy"), b, &label, Tone::Plain);
            ui.tip(&resp, b, &t("Never shown on screen"));
            if resp.clicked && pixo_ui::win::set_clipboard_text(ip) {
                pixo_sound::play("Copy");
                cx.cmds.push(Cmd::Notice { glyph: "\u{E8C8}".into(), title: t("Copied"), sub: t("This PC's address") });
            }
        }
        if live {
            let summary = format!("↓ {}   ↑ {}", fmt::speed_text(peaks[0] as f64), fmt::speed_text(peaks[1] as f64));
            let peaks = rect(c.right()-174., c.y+173., 174., 29.);
            ui.cv.text(&t("Peak"), rect(peaks.x, peaks.y, peaks.w, 12.), &th.text_dim(10.).right());
            ui.cv.text(&summary, rect(peaks.x, peaks.y+12., peaks.w, 17.), &th.number(10.5).right().trim());
        }
    }

    pub(crate) fn battery(&mut self, ui: &mut Ui, cx: &mut Cx, c: Rect) {
        let (th, p, glide) = (cx.th, pal(cx.th), self.glide(ui));
        let Some(b) = self.snap.battery.as_ref() else {
            head(ui, th, c, &t("Battery"), "");
            ui.cv.text(&t(if self.snap.battery_ready { "Not reported" } else { "Reading…" }), rect(c.x, c.y + 24.0, c.w, c.h - 24.0), &th.text_faint(11.0).center().middle());
            return;
        };
        head(ui, th, c, &t("Battery"), &battery_state(b));
        let color = if b.percent.is_some_and(|v| v <= 20) && !b.on_ac { p.hot } else if b.charging { p.good } else { p.readout };
        let line = battery_line(b);
        hero(ui, th, c, b.percent.map(|v| v.to_string()), "%", color, if line == battery_state(b) { "" } else { &line }, th.dim);
        let r = hero_chart(c);
        if !self.hist.watts.is_empty() {
            let top = self.hist.watts.top(10.0);
            let plot = rect(r.x, r.y + 16., r.w, r.h - 16.);
            let ink = if b.charging { p.good } else { p.trace };
            grid(ui, th, plot, ink);
            if let Some(pick) = trace(ui, plot, &Trace { data: &self.hist.watts, top, color: ink, fill: true, limit: None, glide, window_ms: None, thresholds: None, dashed: false }) {
                pick.bubble(ui, th, plot, &pick.value.map_or_else(|| DASH.into(), |v| format!("{v:.1} W")));
            }
            caption(ui, th, r, &format!("{top:.0} W"));
        } else {
            well(ui, th, r);
            ui.cv.text(&t("Power not reported"), r, &th.text_faint(10.5).center().middle());
        }
        let cell = |i: usize| rect(c.x + i as f32 * 116.0, c.y + 104.0, 100.0, 56.0);
        let flow = match b.rate_w {
            Some(w) if w >= 0.5 => t("Charging"),
            Some(w) if w <= -0.5 => t("On battery"),
            Some(_) => t("Idle"),
            None => t("Not reported"),
        };
        fact(ui, th, cell(0), &t("Power"), &battery_watts(b).unwrap_or_default(), "W", &flow, th.ink);
        let health_color = if b.health_pct.is_some_and(|h| h < 70.0) { p.warm } else { th.ink };
        let wear = match (b.full_wh, b.design_wh) {
            (Some(full), Some(design)) => tf("{0:0.0} of {1:0.0} Wh", &[&full, &design]),
            _ => t("not reported"),
        };
        fact(ui, th, cell(1), &t("Health"), &b.health_pct.map(|h| format!("{h:.0}")).unwrap_or_default(), "%", &wear, health_color);
        fact(ui, th, cell(2), &t("Charge cycles"), &b.cycles.map(|n| n.to_string()).unwrap_or_default(), "", &if b.cycles.is_some() { String::new() } else { t("not reported") }, th.ink);
        if let (Some(now), Some(full)) = (b.remaining_wh, b.full_wh.filter(|w| *w > 0.)) {
            let r = rect(c.x, c.y + 172.0, c.w, 26.0);
            ui.cv.text(&t("Charge"), rect(r.x, r.y, r.w, 14.0), &th.text_dim(10.5).trim());
            let mut amount = tf("{0:0.0} of {1:0.0} Wh", &[&now, &full]);
            if ui.contains_mouse(r) { amount.push_str(&format!("  ·  {:.1}%", (100. * now / full).clamp(0., 100.))); }
            ui.cv.text(&amount, rect(r.x, r.y, r.w, 14.0), &th.text(10.5).tabular().right());
            meter(ui, th, id("hw.bat.charge"), rect(r.x, r.y + 19.0, r.w, 4.0), Some((now / full.max(0.1)).clamp(0.0, 1.0)), color, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_says_what_it_knows() {
        let mut b = Battery { on_ac: false, percent: Some(82), rate_w: Some(-14.23), time_left_s: Some(2 * 3600 + 600), ..Battery::default() };
        assert_eq!(battery_line(&b), "2 h 10 min left");
        assert_eq!(battery_watts(&b).as_deref(), Some("−14.2"));
        b = Battery { on_ac: true, charging: true, rate_w: Some(45.2), time_to_full_s: Some(48 * 60), ..b };
        assert_eq!(battery_line(&b), "Full in 48 min");
        assert_eq!(battery_watts(&b).as_deref(), Some("+45.2"));
        // no estimate, a silly estimate, nothing flowing: the state alone, and no watts
        b = Battery { time_to_full_s: Some(5), rate_w: Some(0.2), ..b };
        assert_eq!(battery_line(&b), "Charging");
        assert_eq!(battery_watts(&b), None);
        b = Battery { on_ac: true, charging: false, full: true, rate_w: None, time_left_s: Some(900), ..b };
        assert_eq!(battery_line(&b), "Fully charged");
    }
}
