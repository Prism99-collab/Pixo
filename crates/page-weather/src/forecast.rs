use super::*;
use data::{label, wind};
use pixo_core::loc::{fmt, t_key};
use pixo_ui::{pt, rgb, stop, Color, Paint, Stroke, TextStyle};

fn sky(code: i32, day: bool, turn: bool) -> (Color, Color) {
    let (a, b) = match (code, day) {
        (0..=2, true) if turn => (0x2E2A55, 0xB0603E),
        (0..=2, false) if turn => (0x1D1C40, 0x8E4B45),
        (0 | 1, true) => (0x1B4C88, 0x3C7CC0),
        (0 | 1, false) => (0x070B1C, 0x18224A),
        (2, true) => (0x255079, 0x557FA8),
        (2, false) => (0x0B1024, 0x222A44),
        (45 | 48, true) => (0x393F47, 0x5A616A),
        (45 | 48, false) => (0x181B20, 0x2F333A),
        (71..=77 | 85 | 86, true) => (0x374760, 0x6A7C99),
        (71..=77 | 85 | 86, false) => (0x151C2B, 0x2D3951),
        (95.., _) => (0x16141E, 0x332F48),
        (51..=82, true) => (0x222E3B, 0x3A4A5C),
        (51..=82, false) => (0x0E131A, 0x212A35),
        (_, true) => (0x323E4B, 0x55616E),
        (_, false) => (0x13161C, 0x292E37),
    };
    (rgb(a), rgb(b))
}
fn blend_sky(ui: &mut Ui, key: u64, target: Color) -> Color {
    if ui.st.reduce_motion {
        return target;
    }
    let mut channel = |n, v| ui.tween(mix(key, n), v, 0.32, pixo_ui::Ease::OutCubic);
    Color::rgba(
        channel(0, target.r),
        channel(1, target.g),
        channel(2, target.b),
        1.,
    )
}

fn icon(ui: &mut Ui, x: f32, y: f32, k: f32, code: i32, day: bool) {
    let gold = rgb(0xffcb57);
    let blue = rgb(0x82caff);
    if code <= 2 {
        let sx = if code == 2 { x - 3. * k } else { x };
        let sy = if code == 2 { y - 2. * k } else { y };
        if day {
            ui.cv.fill_circle(pt(sx, sy), 3.5 * k, gold);
            for n in 0..8 {
                let (b, a) = (n as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                ui.cv.line(
                    pt(sx + a * 5. * k, sy + b * 5. * k),
                    pt(sx + a * 6.4 * k, sy + b * 6.4 * k),
                    gold,
                    &Stroke::round(k),
                );
            }
        } else {
            ui.cv.fill_path(
                "M 9 1 A 7 7 0 1 0 15 10 A 7 7 0 0 1 9 1 Z",
                pt(sx - 8. * k, sy - 7. * k),
                k,
                rgb(0xd9e5fc),
            );
        }
        if code < 2 {
            return;
        }
    }
    let cy = y + if code == 2 { 2. * k } else { -k };
    let ink = rgb(0xc8d9e9);
    ui.cv.fill_circle(pt(x + k, cy - 2. * k), 3.9 * k, ink);
    ui.cv.fill_rrect(
        rect(x - 6.5 * k, cy - 2.5 * k, 13. * k, 5.5 * k),
        2.75 * k,
        ink,
    );
    match code {
        95.. => ui.cv.fill_path(
            "M 3 0 L 0 4 H 2 L 1 7 L 6 2 H 4 L 6 0 Z",
            pt(x - 2. * k, cy + 1. * k),
            k,
            gold,
        ),
        45 | 48 => ui
            .cv
            .fill_rect(rect(x - 5. * k, cy + 4. * k, 10. * k, k), ink),
        71..=77 | 85 | 86 => {
            for i in -1..=1 {
                ui.cv
                    .fill_circle(pt(x + i as f32 * 3.5 * k, cy + 5. * k), k, Color::WHITE);
            }
        }
        51..=82 => {
            for i in -1..=1 {
                let dx = x + i as f32 * 3.5 * k;
                ui.cv.line(
                    pt(dx, cy + 4. * k),
                    pt(dx - k, cy + 6. * k),
                    blue,
                    &Stroke::round(k),
                );
            }
        }
        _ => {}
    }
}
fn day_name(date: &str) -> String {
    let Some(d) = date.get(..10) else {
        return String::new();
    };
    let Some(ts) = time::parse_iso(&format!("{d}T12:00:00Z")) else {
        return d.into();
    };
    t(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        [(ts.div_euclid(86400) + 4).rem_euclid(7) as usize])
}
const WINDOW: usize = 6;

// Open-Meteo timestamps are already local to the selected city. Keep all of
// today's readings for day browsing, and filter the rolling view from now.
fn hours_for<'a>(f: &'a Forecast, day: Option<&data::Day>) -> &'a [data::Hour] {
    let first = if let Some(d) = day {
        f.hours
            .partition_point(|h| h.at.get(..10) < d.date.get(..10))
    } else {
        f.hours
            .partition_point(|h| h.at.as_str() < f.current_at.as_str())
    };
    let remaining = &f.hours[first..];
    let n = if let Some(d) = day {
        remaining.partition_point(|h| h.at.get(..10) == d.date.get(..10))
    } else {
        remaining.len().min(24)
    };
    &remaining[..n]
}
// Keep small or flat ranges visible, even at the high end of the scale.
fn temperature_band(track: Rect, low: f32, high: f32) -> Rect {
    let width = (high - low).max(3.).min(track.w);
    let left = ((low + high - width) * 0.5).clamp(track.x, (track.right() - width).max(track.x));
    rect(left, track.y, width, track.h)
}

#[test]
fn temperature_ranges_stay_inside_their_track() {
    let track = rect(10., 0., 50., 4.);
    for (lo, hi) in [(10., 10.), (59., 60.), (60., 60.), (11., 43.)] {
        let bar = temperature_band(track, lo, hi);
        assert!(bar.x >= track.x && bar.right() <= track.right());
        assert!(bar.w >= 3.);
    }
}

impl WeatherPage {
    pub(super) fn forecast(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let neon = th.is_neon();
        let Some(f) = &self.state.last else { return };
        let selected = self
            .selected
            .as_ref()
            .and_then(|v| f.days.iter().position(|d| d.date == *v));
        let chosen = selected.and_then(|i| f.days.get(i));
        let Some(place) = self.state.place.as_ref().map(|p| &p.name) else { return };
        let fh = self.state.fahrenheit.unwrap_or(self.default_f);
        let deg = |n: f64| format!("{:.0}°", if fh { n * 1.8 + 32. } else { n });
        let now = &f.current;
        let window = hours_for(f, chosen);
        let picked = self
            .hour
            .as_ref()
            .and_then(|at| window.iter().find(|h| h.at == *at));
        let code = picked.map_or_else(|| chosen.map_or(now.code, |d| d.code), |h| h.code);
        let day = picked.map_or(chosen.is_some() || now.is_day, |h| h.is_day);
        let x = r.x + if neon { 12. } else { 16. };
        let y = r.y + 4.;
        let rad: f32 = if neon { 3. } else { 7. };
        let white = Color::WHITE;
        let turning =
            chosen.is_none() && picked.is_none() && window.iter().take(2).any(|h| h.is_day != day);
        let (top, bottom) = sky(code, day, turning);
        let top = blend_sky(ui, id("wx.sky.top"), top);
        let bottom = blend_sky(ui, id("wx.sky.bottom"), bottom);
        let moving = cx.current && !ui.st.reduce_motion;
        let clock = if moving { ui.st.time as f32 } else { 0. };
        let pulse = (clock * 0.58).sin();
        // Feather both ends into the existing theme. No opaque card or rings.
        for (center, color, alpha) in [(82., top, 0.68), (132., bottom, 0.52)] {
            ui.cv.fill_ellipse(
                pt(x + 65., y + center),
                102.,
                81.,
                Paint::radial(&[
                    stop(0., color.a(alpha)),
                    stop(0.56, color.a(alpha * 0.58)),
                    stop(1., color.a(0.)),
                ]),
            );
        }
        let orb = if day { rgb(0xffc65b) } else { rgb(0x89beff) };
        let orb = blend_sky(ui, id("wx.sky.orb"), orb);
        ui.cv.fill_circle(
            pt(x + 118., y + 55.),
            43. + pulse * 2.,
            Paint::radial(&[
                stop(0., orb.a(if code <= 2 { 0.37 } else { 0.12 })),
                stop(1., orb.a(0.)),
            ]),
        );
        if !day || code >= 51 {
            let snow = matches!(code, 71..=77 | 85 | 86);
            for i in 1..=22 {
                let dx = x + 6. + (i * 83 % 142) as f32;
                let phase = ((i * 59) as f32
                    + if code >= 51 {
                        clock * if snow { 10. } else { 39. }
                    } else {
                        0.
                    })
                    % 160.;
                let dy = y + 19. + phase;
                let fade = (phase / 160. * std::f32::consts::PI).sin();
                if snow || code < 51 {
                    ui.cv.fill_circle(
                        pt(dx, dy),
                        0.85,
                        white.fade(fade * (0.30 + 0.14 * (clock + i as f32).sin())),
                    );
                } else {
                    ui.cv.line(
                        pt(dx, dy),
                        pt(dx - 1., dy + 4.),
                        white.fade(0.24 * fade),
                        &Stroke::round(0.8),
                    );
                }
            }
        }
        if moving {
            ui.wake_in(if code >= 51 { 1. / 24. } else { 1. / 12. });
        }
        icon(ui, x + 118., y + 55. + pulse * 1.4, 2.55, code, day);
        let city = rect(x + 8., y + 5., 100., 23.);
        let location = ui.interact(id("weather.place"), city);
        if location.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.tip(
            &location,
            city,
            &format!("{} · {}", place, t("Change the place")),
        );
        ui.cv.text(
            "\u{E707}",
            rect(x + 9., y + 5., 14., 23.),
            &TextStyle::icon(12., white).middle(),
        );
        ui.cv.text(
            place,
            rect(x + 26., y + 5., 80., 23.),
            &th.title(13.).middle().trim().color(white),
        );
        let unit = rect(x + 110., y + 6., 32., 21.);
        let toggle = ui.interact(id("weather.unit"), unit);
        if toggle.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.tip(&toggle, unit, &t("Celsius or Fahrenheit"));
        ui.cv.fill_rrect(
            unit,
            rad.min(6.),
            white.fade(if toggle.hovered { 0.29 } else { 0.15 }),
        );
        ui.cv.text(
            if fh { "°F" } else { "°C" },
            unit,
            &th.text(11.).middle().center().color(white),
        );
        let temp = deg(picked.map_or_else(|| chosen.map_or(now.temp, |d| d.max), |h| h.temp));
        ui.cv.text(
            &temp,
            rect(x + 9., y + 28., 94., 54.),
            &th.number(if temp.chars().count() > 3 { 34. } else { 44. })
                .color(white)
                .middle()
                .trim(),
        );
        ui.cv.text(
            &t(label(code)),
            rect(x + 11., y + 80., 132., 20.),
            &th.title(12.).color(white).trim(),
        );
        let info = rect(x + 9., y + 98., 134., 20.);
        if let Some(at) = picked
            .map(|h| h.at.as_str())
            .or_else(|| chosen.map(|d| d.date.as_str()))
        {
            let tag = if picked.is_some() {
                format!(
                    "{} {}  ·  {}",
                    day_name(at),
                    at.get(11..16).unwrap_or(""),
                    t("Now")
                )
            } else {
                format!(
                    "{} {}  ·  {}",
                    day_name(at),
                    at.get(5..10).unwrap_or(""),
                    t("Now")
                )
            };
            let back = row_button(ui, th, id("wx.now"), info);
            ui.tip(&back, info, &t("Return to current weather"));
            ui.cv
                .text(&tag, info, &th.text(11.).color(th.accent).middle().trim());
            if back.clicked {
                self.select_day(None);
                ui.animate();
                return;
            }
        }
        let summary = picked
            .and_then(|h| f.days.iter().find(|d| d.date.get(..10) == h.at.get(..10)))
            .or(chosen)
            .or(f.days.first());
        if let Some(d) = summary {
            ui.cv.text(
                &fmt("High {0} · low {1}", &[&deg(d.max), &deg(d.min)]),
                rect(x + 11., y + 120., 132., 17.),
                &th.title(11.5).color(white).trim(),
            );
        }
        let details = if let Some(h) = picked {
            let mut rows = vec![match h.humidity {
                Some(v) => format!("{}% {} · {}% {}", h.rain, t("rain"), v, t("humidity")),
                None => fmt("{0}% rain", &[&h.rain]),
            }];
            if let Some(v) = h.wind {
                rows.push(format!(
                    "{} {}",
                    t("Wind"),
                    wind(v, &cx.settings.wind_unit, fh)
                ));
            }
            rows
        } else if let Some(d) = chosen {
            vec![fmt("{0}% rain", &[&d.rain])]
        } else {
            vec![
                format!(
                    "{} {} · {}% {}",
                    t("Feels"),
                    deg(now.feels),
                    now.humidity,
                    t("humidity")
                ),
                format!(
                    "{} {}",
                    t("Wind"),
                    wind(now.wind, &cx.settings.wind_unit, fh)
                ),
            ]
        };
        for (i, line) in details.iter().enumerate() {
            ui.cv.text(
                line,
                rect(x + 11., y + 139. + i as f32 * 15., 132., 15.),
                &th.text(11.).color(white.fade(0.9)).trim(),
            );
        }
        let foot = rect(x + 10., y + 174., 132., 26.);
        ui.cv
            .fill_rect(rect(foot.x, foot.y, foot.w, 1.), white.fade(0.2));
        let refresh = ui.interact(id("weather.refresh"), foot);
        if refresh.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.tip(&refresh, foot, "Open-Meteo · Refresh");
        let updated = time::local_from_unix(time::parse_iso(&f.fetched_utc).unwrap_or(0));
        let status = if self.failed {
            t("No connection · try again")
        } else if self.fetching.is_some() {
            t("Updating…")
        } else {
            fmt(
                "Updated {0}",
                &[&format!("{:02}:{:02}", updated.hour, updated.minute)],
            )
        };
        ui.cv.text(
            "\u{E72C}",
            rect(foot.x, foot.y, 14., 26.),
            &TextStyle::icon(10., white).middle(),
        );
        ui.cv.text(
            &status,
            rect(foot.x + 16., foot.y, 115., 26.),
            &th.text(10.).middle().trim().color(white),
        );
        let x = x + 166.;
        let w = r.right() - x - 14.;
        let max_offset = window.len().saturating_sub(WINDOW);
        self.offset = self.offset.min(max_offset);
        let arrows = !self.overview && max_offset > 0;
        if arrows {
            let wheel = pixo_kit::wheel_step(ui, id("wx.hours.scroll"), rect(x, y, w, 61.));
            let mut delta = if wheel < 0. {
                1
            } else if wheel > 0. {
                -1
            } else {
                0
            };
            for (left, enabled, mark) in [
                (true, self.offset > 0, "\u{E76B}"),
                (false, self.offset < max_offset, "\u{E76C}"),
            ] {
                let b = rect(if left { x } else { x + w - 19. }, y + 12., 19., 36.);
                if enabled {
                    if row_button(ui, th, mix(id("wx.shift"), left as u64), b).clicked {
                        delta = if left {
                            -(WINDOW as isize)
                        } else {
                            WINDOW as isize
                        };
                    }
                }
                ui.cv.text(
                    mark,
                    b,
                    &TextStyle::icon(11., if enabled { th.ink } else { th.faint })
                        .middle()
                        .center(),
                );
            }
            let next = self.offset.saturating_add_signed(delta).min(max_offset);
            if next != self.offset {
                self.offset = next;
                self.hour = None;
                ui.animate();
            }
        }
        let (start, stride, count) = if self.overview { (0, 3, 8) } else { (self.offset, 1, WINDOW) };
        let hours = window.iter().skip(start).step_by(stride).take(count);
        let (low, hi) = hours.clone().fold((f64::INFINITY, f64::NEG_INFINITY),
            |(lo, hi), h| (lo.min(h.temp), hi.max(h.temp)));
        let margin = if arrows { 19. } else { 0. };
        let width = (w - 2. * margin) / hours.len().max(1) as f32;
        let mut prev: Option<pixo_ui::Point> = None;
        for (i, h) in hours.clone().enumerate() {
            let cell = rect(x + margin + width * i as f32, y, width, 60.);
            let hit = row_button(ui, th, mix(id("wx.hours"), id(&h.at)), cell);
            let active = self.hour.as_ref() == Some(&h.at);
            if active {
                ui.cv.fill_rrect(cell, 5., th.accent.fade(0.16));
            }
            if hit.clicked {
                self.hour = (!active).then(|| h.at.clone());
                ui.animate();
            }
            let hour = if i == 0
                && (self.offset == 0 || self.overview)
                && chosen.is_none()
                && (f.current_at.is_empty() || h.at.starts_with(&f.current_at))
            {
                t_key("Now (hourly forecast)", "Now")
            } else {
                let digits = h.at.get(11..13).unwrap_or("–");
                match digits.parse::<u8>() {
                    Ok(hour) if self.twelve_hour => format!(
                        "{}{}",
                        (hour % 24 + 11) % 12 + 1,
                        if hour >= 12 { "pm" } else { "am" }
                    ),
                    _ => digits.into(),
                }
            };
            ui.cv.text(
                &hour,
                rect(cell.x, y, width, 13.),
                &th.text_dim(10.).center().middle().trim(),
            );
            icon(ui, cell.cx(), y + 23., 0.91, h.code, h.is_day);
            let p = pt(
                cell.cx(),
                y + 45. - ((h.temp - low) / (hi - low).max(1.)) as f32 * 10.,
            );
            if let Some(a) = prev {
                // Local coordinates keep the curve cache stable while the page slides.
                let dx = p.x - a.x;
                let dy = p.y - a.y;
                let curve = format!(
                    "M0 0 C{:.2} 0 {:.2} {dy:.2} {dx:.2} {dy:.2}",
                    dx * 0.45,
                    dx * 0.55
                );
                ui.cv
                    .stroke_path(&curve, a, 1., rgb(0xf5c451), &Stroke::round(1.5));
            }
            prev = Some(p);
            ui.cv.fill_circle(p, 1.8, rgb(0xf5c451));
            ui.cv.text(
                &deg(h.temp),
                rect(cell.x, y + 47., width, 14.),
                &th.number(10.).center().middle(),
            );
            if hit.hovered {
                ui.tip(&hit, cell, &format!("{} · {} · {}% {}",
                    deg(h.temp), t(label(h.code)), h.rain, t("rain")));
            }
        }
        if hours.len() == 0 {
            ui.cv.text(
                &t("No hourly data"),
                rect(x, y, w, 60.),
                &th.text_dim(11.).center().middle(),
            );
        }
        let first = if selected.unwrap_or(0) >= 7 { 7 } else { 0 };
        let tabs = f.days.len() > 7;
        if capsule(
            ui,
            th,
            id("wx.resolution"),
            rect(x + w - 42., y + 63., 42., 21.),
            if self.overview { "3h" } else { "1h" },
            Tone::Plain,
        )
        .clicked
        {
            self.overview = !self.overview;
            self.offset = 0;
            self.hour = None;
            ui.animate();
        }
        if tabs {
            if let Some(tab) = pixo_kit::tab_segment(
                ui,
                th,
                id("wx.week"),
                rect(x, y + 63., w - 47., 21.),
                &[&t("Next 7 days"), &t("Next week")],
                first / 7,
            ) {
                self.offset = 0;
                self.hour = None;
                self.selected = if tab == 0 {
                    None
                } else {
                    Some(f.days[7].date.clone())
                };
            }
        }
        let top = 87.;
        let rh = (204. - top) / 7.;
        let days = f.days.iter().skip(first).take(7);
        let min = days.clone().map(|d| d.min).fold(f64::INFINITY, f64::min);
        let max = days
            .clone()
            .map(|d| d.max)
            .fold(f64::NEG_INFINITY, f64::max);
        for (i, d) in days.enumerate() {
            let row = rect(x, y + top + i as f32 * rh, w, rh);
            let active = selected == Some(first + i);
            let key = mix(id("wx.days"), id(&d.date));
            let h = ui.interact(key, row);
            let focus = ui.fade(mix(key, 1), active || h.hovered, 0.14);
            {
                if h.hovered {
                    ui.cursor(Cursor::Hand);
                }
                if focus > 0.01 {
                    ui.cv.fill_rrect(row, 5., th.accent.fade(0.17 * focus));
                }
                if h.clicked {
                    self.offset = 0;
                    self.hour = None;
                    ui.animate();
                    // A second click in week two must not silently switch tabs.
                    self.selected = if active && first == 0 { None } else { Some(d.date.clone()) };
                    pixo_sound::play("Tap");
                }
            }
            if h.hovered {
                ui.tip(&h, row, &format!("{} · {} · {}% {}",
                    d.date.get(..10).unwrap_or(""), t(label(d.code)), d.rain, t("rain")));
            }
            let day = if first + i == 0 {
                t_key("Today (daily forecast)", "Today")
            } else {
                day_name(&d.date)
            };
            ui.cv.text(
                &day,
                rect(x + 3., row.y, 45., rh),
                &th.text(10.5).middle().trim(),
            );
            icon(ui, x + 57., row.cy(), 0.85 + 0.09 * focus, d.code, true);
            if d.rain >= 10 {
                ui.cv.text(
                    &format!("{}%", d.rain),
                    rect(x + 67., row.y, 33., rh),
                    &th.text(10.).middle().center().color(rgb(0x6cb4ff)),
                );
            }
            ui.cv.text(
                &deg(d.min),
                rect(x + 99., row.y, 33., rh),
                &th.text_dim(10.5).middle().right(),
            );
            ui.cv.text(
                &deg(d.max),
                rect(row.right() - 32., row.y, 31., rh),
                &th.number(10.5).middle().center(),
            );
            let track = rect(x + 139., row.cy() - 2. - focus * 0.7, w - 173., 4. + focus * 1.4);
            ui.cv.fill_rrect(track, 2., th.line);
            let at =
                |a: f64| track.x + track.w * ((a - min) / (max - min).max(1.)).clamp(0., 1.) as f32;
            ui.cv.fill_rrect(
                temperature_band(track, at(d.min), at(d.max)),
                2.,
                Paint::horizontal(&[stop(0., rgb(0x6cb4ff)), stop(1., rgb(0xf5c451))]),
            );
            if first + i == 0 {
                ui.cv.fill_circle(pt(at(now.temp), row.cy()), 2.5, th.ink);
            }
        }
        if toggle.clicked {
            self.state.fahrenheit = Some(!fh);
            self.save();
            pixo_sound::play("Tap");
        }
        if location.clicked {
            self.finding = true;
        }
        if refresh.clicked {
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_and_daily_views_keep_each_local_hour() {
        let f = data::sample().last.unwrap();
        let rolling = hours_for(&f, None);
        assert_eq!(rolling.len(), 24);
        assert_eq!(rolling[0].at, "2026-05-01T12:00");
        assert_eq!(rolling[23].at, "2026-05-02T11:00");
        for day in &f.days {
            let hours = hours_for(&f, Some(day));
            assert_eq!(hours.len(), 24);
            for (n, h) in hours.iter().enumerate() {
                assert_eq!(h.at, format!("{}T{n:02}:00", day.date));
            }
        }
    }

    #[test]
    fn neon_clicks_change_days_hours_and_resolution() {
        use pixo_kit::{Menu, Theme};
        use pixo_ui::{Gfx, Input, UiState};
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 218, 1.).unwrap();
        let mut page = WeatherPage::sample();
        let mut input = Input::default();
        input.mouse_in = true;
        let mut st = UiState::default();
        let mut cx = Cx {
            settings: &mut Default::default(),
            th: &Theme::for_key("neon", 12),
            menu: &mut Menu::default(),
            cmds: &mut Vec::new(),
            current: true,
        };
        for (n, (x, y)) in [
            (208., 116.),
            (417., 34.),
            (215., 34.),
            (401., 78.),
            (323., 78.),
            (208., 99.),
            (81., 110.),
        ]
        .into_iter()
        .enumerate()
        {
            input.mouse = pt(x, y);
            for frame in 0..3 {
                input.down[0] = frame == 1;
                input.pressed[0] = frame == 1;
                input.released[0] = frame == 2;
                let mut ui = Ui::begin(
                    surface.begin(&gfx),
                    &mut input,
                    &mut st,
                    (n * 3 + frame) as f64 * 0.1,
                );
                page.forecast(&mut ui, &mut cx, rect(0., 0., 440., 218.));
                surface.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
            match n {
                0 => assert_eq!(page.selected.as_deref(), Some("2026-05-02")),
                1 => assert_eq!(page.offset, 6),
                2 => assert_eq!(page.hour.as_deref(), Some("2026-05-02T06:00")),
                3 => assert!(page.overview && page.hour.is_none()),
                4 | 5 => assert_eq!(page.selected.as_deref(), Some("2026-05-08")),
                _ => assert!(page.selected.is_none()),
            }
        }
    }
}
