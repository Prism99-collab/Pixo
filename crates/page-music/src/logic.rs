//! The Music page's arithmetic, kept apart from drawing so it can be tested: times, views, sizes, the sleep
//! timer, the cover's soft background, the five voices the visualizer listens to.

use std::time::Duration;

/// What the content area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The cover and the song on the left, the words on the right.
    Lyrics,
    /// The words alone, big and centred.
    Stage,
    /// The art large, the song's names, the line now.
    Cover,
    /// The cover as a record on a turntable, with the visualizer.
    Disc,
}

impl View {
    pub fn key(self) -> &'static str {
        match self {
            View::Lyrics => "lyrics",
            View::Stage => "stage",
            View::Cover => "cover",
            View::Disc => "disc",
        }
    }
    pub fn from_key(key: &str) -> View {
        match key {
            "stage" => View::Stage,
            "cover" => View::Cover,
            "disc" => View::Disc,
            _ => View::Lyrics,
        }
    }
    /// The view button moves to this one.
    pub fn next(self) -> View {
        match self {
            View::Lyrics => View::Stage,
            View::Stage => View::Cover,
            View::Cover => View::Disc,
            View::Disc => View::Lyrics,
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            View::Lyrics => "\u{E8D6}",
            View::Stage => "\u{E8D2}",
            View::Cover => "\u{E8B9}",
            View::Disc => "\u{E958}",
        }
    }
    /// The words are on screen as a column.
    pub fn has_words(self) -> bool {
        matches!(self, View::Lyrics | View::Stage)
    }
}

/// The view in effect: with lyrics off, the two views made of words fall back to the cover.
pub fn view_of(setting: &str, lyrics_online: bool) -> View {
    let v = View::from_key(setting);
    if !lyrics_online && v.has_words() {
        View::Cover
    } else {
        v
    }
}

/// The words' sizes: (the other lines, the line being sung).
pub fn sizes(size: &str, stage: bool) -> (f32, f32) {
    match (size, stage) {
        ("s", false) => (12.0, 14.0),
        ("l", false) => (14.5, 18.0),
        (_, false) => (13.0, 16.0),
        ("s", true) => (14.0, 17.0),
        ("l", true) => (17.0, 22.0),
        _ => (15.5, 19.5),
    }
}

/// "3:07", "1:02:09".
pub fn clock(t: Duration) -> String {
    let s = t.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Progress inside the current timed line. Duplicate timestamps have no span.
pub fn line_fraction(pos:Duration,offset:i32,start:Duration,end:Duration)->f32 {
    let span=end.saturating_sub(start).as_millis();
    if span==0{return 0.;}
    let delta=pos.as_millis() as i128+offset as i128-start.as_millis() as i128;
    (delta as f32/span as f32).clamp(0.,1.)
}

#[test]
fn progress_respects_lyric_timing_and_seeks(){
    let s=Duration::from_secs;
    assert_eq!(line_fraction(s(11),500,s(10),s(13)),0.5);
    assert_eq!(line_fraction(s(10),-500,s(10),s(13)),0.);
    assert_eq!(line_fraction(s(16),0,s(10),s(13)),1.);
    assert_eq!(line_fraction(s(16),0,s(10),s(10)),0.);
}
/// The right-hand time: what's left ("-2:07") or the song's length.
pub fn right_time(pos: Duration, dur: Duration, remaining: bool) -> String {
    if dur.is_zero() {
        String::new()
    } else if remaining {
        format!("-{}", clock(dur.saturating_sub(pos)))
    } else {
        clock(dur)
    }
}

/// One notch of the wheel on the song's bar, in seconds.
pub fn seek_step(setting: i32) -> u64 {
    setting.clamp(1, 60) as u64
}

/// Where the wheel takes the song: `notches` up is forward.
pub fn wheel_seek(pos: Duration, dur: Duration, notches: f32, step: u64) -> Duration {
    let step = Duration::from_secs(step);
    let to = if notches > 0.0 { pos + step } else { pos.saturating_sub(step) };
    to.min(dur)
}

/// The speaker's glyph for a level.
pub fn vol_glyph(v: f32) -> &'static str {
    if v <= 0.001 {
        "\u{E74F}"
    } else if v < 0.34 {
        "\u{E993}"
    } else if v < 0.67 {
        "\u{E994}"
    } else {
        "\u{E995}"
    }
}

/// The level the speaker button goes to: silent, or back to where it was (never under a tenth).
pub fn mute_toggle(now: f32, before: f32) -> f32 {
    if now > 0.01 {
        0.0
    } else {
        before.max(0.1)
    }
}

/// The sync nudge as shown: "+0.5 s", "−1.25 s"; None when the words are in time.
pub fn nudge_label(offset_ms: i32) -> Option<String> {
    if offset_ms == 0 {
        return None;
    }
    // (a quarter second is a step: two decimals then, so 0.25 never reads as 0.2)
    let (sign, s) = (if offset_ms > 0 { "+" } else { "\u{2212}" }, offset_ms.abs() as f32 / 1000.0);
    Some(if offset_ms % 100 == 0 { format!("{sign}{s:.1} s") } else { format!("{sign}{s:.2} s") })
}

pub fn nudge(offset_ms: i32, delta: i32) -> i32 {
    (offset_ms + delta).clamp(-10_000, 10_000)
}

/// The sleep timer: the music pauses by itself after some minutes, or when this song ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sleep {
    #[default]
    Off,
    Minutes(u32),
    Song,
}

impl Sleep {
    /// Off › 15 › 30 › 60 › the end of this song › off.
    pub fn next(self) -> Sleep {
        match self {
            Sleep::Off => Sleep::Minutes(15),
            Sleep::Minutes(15) => Sleep::Minutes(30),
            Sleep::Minutes(30) => Sleep::Minutes(60),
            Sleep::Minutes(60) => Sleep::Song,
            _ => Sleep::Off,
        }
    }
}

/// Is it time to pause? `left`: what remains of the timer; `song`: the song now, `armed_on`: the one it was set on.
pub fn sleep_due(mode: Sleep, left: Duration, playing: bool, pos: Duration, dur: Duration, song: &str, armed_on: &str) -> bool {
    match mode {
        Sleep::Off => false,
        Sleep::Minutes(_) => left.is_zero(),
        Sleep::Song => playing && (!dur.is_zero() && dur.saturating_sub(pos) < Duration::from_millis(1300) || !armed_on.is_empty() && song != armed_on),
    }
}

/// The web search chosen in Settings → Search.
pub fn engine_url(key: &str) -> &'static str {
    match key {
        "bing" => "https://www.bing.com/search?q=",
        "duckduckgo" => "https://duckduckgo.com/?q=",
        "brave" => "https://search.brave.com/search?q=",
        _ => "https://www.google.com/search?q=",
    }
}

/// The line under a found song's title: the artist, and the album unless it's the song's own name.
pub fn found_sub(title: &str, artist: &str, album: Option<&str>) -> String {
    match album {
        Some(a) if !a.is_empty() && !a.eq_ignore_ascii_case(title) => format!("{artist} · {a}"),
        _ => artist.to_string(),
    }
}

/// "Title · Artist" without a dangling dot.
pub fn stage_title(title: &str, artist: &str) -> String {
    format!("{title} · {artist}").trim_end_matches([' ', '·']).to_string()
}

/// "Title — Artist" for the clipboard.
pub fn copy_name(title: &str, artist: &str) -> String {
    format!("{title} — {artist}").trim_matches([' ', '—']).to_string()
}

/// Where the column of words rests so the line at `top` (of height `h`) sits at `anchor` of the view.
pub fn follow_y(top: f32, h: f32, host_h: f32, anchor: f32) -> f32 {
    (host_h * anchor - (top + h / 2.0)).round()
}

/// Keep all travel in a burst, dropping unfinished motion on reversal.
pub fn scroll_target(shown: f32, target: f32, wheel: f32, height: f32, total: f32) -> f32 {
    let base = if (target - shown) * wheel < 0. { shown } else { target };
    wheel_y(base, wheel, height, total)
}

#[test]
fn repeated_scroll_keeps_distance_but_reverses_from_visible_position() {
    assert_eq!(scroll_target(-10., -54., -1., 100., 500.), -108.);
    assert_eq!(scroll_target(-30., -108., 0.5, 100., 500.), -3.);
}

/// The wheel over the words: `notches` up shows earlier lines; the column never leaves the view.
pub fn wheel_y(cur: f32, notches: f32, host_h: f32, total: f32) -> f32 {
    let (lo, hi) = ((host_h * 0.4 - total).min(0.0), host_h * 0.4);
    (cur + notches * 54.0).clamp(lo, hi)
}

// ───────────────────────────── the cover as a soft background ─────────────────────────────

/// One pass of a box blur along rows or columns (the edges repeat their last pixel).
pub fn box_blur(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (n, lines) = if horizontal { (w, h) } else { (h, w) };
    let k = 1.0 / (2 * r + 1) as f32;
    let (ri, last) = (r as isize, n as isize - 1);
    for l in 0..lines {
        for c in 0..3 {
            let at = |i: isize| {
                let i = i.clamp(0, last) as usize;
                (if horizontal { l * w + i } else { i * w + l }) * 3 + c
            };
            let mut sum: f32 = (-ri..=ri).map(|i| src[at(i)]).sum();
            for i in 0..n as isize {
                dst[at(i)] = sum * k;
                sum += src[at(i + ri + 1)] - src[at(i - ri)];
            }
        }
    }
}

/// The cover brought down to about 96 px across and blurred like a lens out of focus (three box passes make a
/// gaussian), as much as Settings asks: stretched over the page it's a smooth wash of the cover's colours.
/// `px`: BGRA, top row first; `crop`: the part to use, as fractions (x, y, w, h). Returns opaque BGRA.
pub fn soft_art(px: &[u8], w: usize, h: usize, crop: [f32; 4], blur_percent: i32) -> Option<(u32, u32, Vec<u8>)> {
    if w < 4 || h < 4 || px.len() < w * h * 4 {
        return None;
    }
    let x0 = ((crop[0].clamp(0.0, 1.0) * w as f32) as usize).min(w - 4);
    let y0 = ((crop[1].clamp(0.0, 1.0) * h as f32) as usize).min(h - 4);
    let cw = ((crop[2].clamp(0.0, 1.0) * w as f32) as usize).clamp(4, w - x0);
    let ch = ((crop[3].clamp(0.0, 1.0) * h as f32) as usize).clamp(4, h - y0);
    let f = (cw / 96).max(1);
    let (ow, oh) = (cw / f, (ch / f).min(384));
    if ow < 2 || oh < 2 {
        return None;
    }
    let mut img = vec![0f32; ow * oh * 3];
    let area = (f * f) as f32;
    for y in 0..oh {
        for x in 0..ow {
            let mut sum = [0f32; 3];
            for dy in 0..f {
                let row = ((y0 + y * f + dy) * w + x0 + x * f) * 4;
                for dx in 0..f {
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += px[row + dx * 4 + c] as f32;
                    }
                }
            }
            for c in 0..3 {
                img[(y * ow + x) * 3 + c] = sum[c] / area;
            }
        }
    }
    let r = (blur_percent.clamp(0, 100) as f32 / 100.0 * 7.0).round() as usize;
    if r > 0 {
        let mut tmp = vec![0f32; img.len()];
        for _ in 0..3 {
            box_blur(&img, &mut tmp, ow, oh, r, true);
            box_blur(&tmp, &mut img, ow, oh, r, false);
        }
    }
    let mut out = vec![255u8; ow * oh * 4];
    for i in 0..ow * oh {
        for c in 0..3 {
            out[i * 4 + c] = (img[i * 3 + c] + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    Some((ow as u32, oh as u32, out))
}

/// A made-up cover for pictures: a dusk sky, a low sun, a road to it. BGRA, `n` × `n`.
pub fn demo_cover(n: usize) -> Vec<u8> {
    let mut out = vec![255u8; n * n * 4];
    let k = 240.0 / n as f32;
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    for py in 0..n {
        for px in 0..n {
            let (x, y) = ((px as f32 + 0.5) * k, (py as f32 + 0.5) * k);
            let mut c = mix([43.0, 20.0, 79.0], [255.0, 122.0, 89.0], y / 240.0);
            let d = ((x - 120.0).powi(2) + (y - 150.0).powi(2)).sqrt();
            if d < 70.0 {
                c = mix(c, mix([255.0, 224.0, 138.0], [255.0, 176.0, 96.0], d / 70.0), 1.0 - d / 70.0);
            }
            if d < 34.0 {
                c = [255.0, 216.0, 122.0];
            }
            if y >= 160.0 {
                c = [26.0, 12.0, 46.0];
                let t = (y - 160.0) / 80.0;
                if x >= 108.0 - 88.0 * t && x <= 132.0 + 88.0 * t {
                    c = [46.0, 26.0, 68.0];
                }
                for i in 0..5 {
                    let top = 168.0 + i as f32 * 15.0 + (i * i) as f32 * 2.0;
                    if (118.0..122.0).contains(&x) && y >= top && y < top + 6.0 + i as f32 * 2.0 {
                        c = [255.0, 200.0, 122.0];
                    }
                }
            }
            let i = (py * n + px) * 4;
            out[i] = c[2] as u8;
            out[i + 1] = c[1] as u8;
            out[i + 2] = c[0] as u8;
        }
    }
    out
}

// ───────────────────────────── the five voices ─────────────────────────────

/// The levels a still visualizer rests at.
pub const REST: [f32; 5] = [0.28, 0.42, 0.55, 0.42, 0.28];

/// Windows gives one loudness per channel, not a spectrum: five voices are told apart by time instead. The body
/// of the sound (slow), the sound itself, its punches (what rises above the body), its sparkle (how fast it
/// changes). One step is a thirtieth of a second.
#[derive(Clone, Debug)]
pub struct Meter {
    low: f32,
    prev: f32,
    raw: [f32; 5],
    fall: [f32; 5],
    pub level: [f32; 5],
    /// How loud it is overall, smoothed (the waves flow faster with it).
    pub loud: f32,
    /// A pulse: quick up, slow down (the record's glow).
    pub beat: f32,
    owed: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Meter { low: 0.0, prev: 0.0, raw: REST, fall: [0.0; 5], level: REST, loud: 0.0, beat: 0.0, owed: 0.0 }
    }
}

impl Meter {
    pub const STEP: f32 = 1.0 / 30.0;

    /// Feeds `dt` seconds of time; `read` is asked for the peaks (left, right) once per step taken.
    pub fn advance(&mut self, dt: f32, time: f64, read: &mut dyn FnMut() -> Option<(f32, f32)>) {
        self.owed = (self.owed + dt).min(0.2);
        // Repeated f32 subtraction can leave the final tick a few ulps short.
        while self.owed + Self::STEP * 4.0 * f32::EPSILON >= Self::STEP {
            self.owed = (self.owed - Self::STEP).max(0.0);
            self.step(read(), time);
        }
    }

    pub fn step(&mut self, peaks: Option<(f32, f32)>, time: f64) {
        let t = time as f32;
        let Some((left, right)) = peaks else {
            // no meter to read: a calm wave of its own
            for (i, l) in self.level.iter_mut().enumerate() {
                *l = 0.32 + 0.22 * (t * 2.1 - i as f32 * 0.8).sin();
            }
            self.loud = 0.25;
            self.beat += (0.3 - self.beat) * 0.18;
            return;
        };
        let loud = left.max(right).max(0.0).sqrt();
        self.low += (loud - self.low) * 0.13;
        let punch = ((loud - self.low) * 2.8).clamp(0.0, 1.0);
        let sparkle = ((loud - self.prev).abs() * 4.5).clamp(0.0, 1.0);
        self.prev = loud;
        let (l, r) = (left.max(0.0).sqrt(), right.max(0.0).sqrt());
        let lr = l.max(r).max(0.001);
        let drive = [sparkle * 0.6 + loud * 0.32, punch * 0.8 + loud * 0.42, loud * 1.1, punch * 0.65 + self.low * 0.45, self.low * 0.62 + sparkle * 0.35];
        for i in 0..5 {
            let side = if i < 2 { l / lr } else if i > 2 { r / lr } else { 1.0 };
            let ripple = 0.08 * (0.5 + 0.5 * (t * 4.6 - i as f32 * 0.95).sin()) * (1.0 - (loud * 1.4).clamp(0.0, 1.0));
            let centre = 1.0 - 0.1 * (i as f32 - 2.0).abs();
            let target = 0.16 + 0.84 * (drive[i] * centre * (0.85 + 0.15 * side)).clamp(0.0, 1.0) + ripple;
            if target >= self.raw[i] {
                self.raw[i] += (target - self.raw[i]) * 0.72; // up on the beat
                self.fall[i] = 0.0;
            } else {
                self.fall[i] = (self.fall[i] + 0.0145).min(0.11); // then down, faster and faster, like a weight
                self.raw[i] = target.max(self.raw[i] - self.fall[i]);
            }
        }
        for i in 0..5usize {
            let (a, b) = (self.raw[i.saturating_sub(1)], self.raw[(i + 1).min(4)]);
            self.level[i] = self.raw[i] * 0.7 + (a + b) * 0.15;
        }
        self.loud += (loud.clamp(0.0, 1.0) - self.loud) * 0.2;
        self.beat += (loud - self.beat) * if loud > self.beat { 0.5 } else { 0.13 };
    }

    /// Settles toward the resting shape (paused, or a still visualizer).
    pub fn rest(&mut self, dt: f32) {
        let k = (dt * 6.0).min(1.0);
        for i in 0..5 {
            self.level[i] += (REST[i] - self.level[i]) * k;
            self.raw[i] = self.level[i];
        }
        self.loud += (0.0 - self.loud) * k;
        self.beat += (0.0 - self.beat) * k;
    }

    pub fn resting(&self) -> bool {
        self.loud < 0.01 && self.beat < 0.01 && (0..5).all(|i| (self.level[i] - REST[i]).abs() < 0.005)
    }
}

/// How tall the visualizer swells at a place along it (0..1): the five voices, blended smoothly between.
pub fn level_at(levels: &[f32; 5], u: f32) -> f32 {
    let f = u.clamp(0.0, 1.0) * 4.0;
    let i = (f as usize).min(3);
    let t = f - i as f32;
    let s = t * t * (3.0 - 2.0 * t);
    let v = levels[i] + (levels[i + 1] - levels[i]) * s;
    (0.12 + v * 0.95).clamp(0.0, 1.0)
}

/// The visualizer's styles, in the order the chip shows them.
pub const WAVES: [(&str, &str); 8] = [("ribbon", "Ribbon"), ("pillars", "Pillars"), ("bounce", "Bounce"), ("pulse", "Pulse"), ("mirror", "Mirror"), ("silk", "Silk"), ("spikes", "Spikes"), ("dots", "Dots")];

pub fn wave_key(setting: &str) -> &'static str {
    WAVES.iter().find(|w| w.0 == setting).map_or("ribbon", |w| w.0)
}

/// The chip's name: the style, or "Still".
pub fn wave_name(setting: &str, animated: bool) -> &'static str {
    if !animated {
        return "Still";
    }
    WAVES.iter().find(|w| w.0 == setting).map_or("Ribbon", |w| w.1)
}

/// Ribbon › Pillars › … › Dots › Still › Ribbon: (the style, animated).
pub fn wave_next(setting: &str, animated: bool) -> (&'static str, bool) {
    if !animated {
        return (WAVES[0].0, true);
    }
    let i = WAVES.iter().position(|w| w.0 == setting).unwrap_or(0);
    if i == WAVES.len() - 1 {
        (WAVES[i].0, false)
    } else {
        (WAVES[i + 1].0, true)
    }
}

/// The mixer's order: apps playing now first, then the rest by name; Windows' system sounds last.
pub fn mixer_sort(apps: &mut [pixo_audio::App]) {
    apps.sort_by(|a, b| a.is_system.cmp(&b.is_system).then(b.active.cmp(&a.active)).then_with(|| a.key.to_lowercase().cmp(&b.key.to_lowercase())));
}

/// The order of the mixer's rows kept steady: rows that are gone leave, new apps join at the end.
pub fn mixer_keep(order: &mut Vec<String>, apps: &[pixo_audio::App]) {
    order.retain(|k| apps.iter().any(|a| a.key.eq_ignore_ascii_case(k)));
    let mut fresh: Vec<pixo_audio::App> = apps.iter().filter(|a| !order.iter().any(|k| k.eq_ignore_ascii_case(&a.key))).cloned().collect();
    mixer_sort(&mut fresh);
    order.extend(fresh.into_iter().map(|a| a.key));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_player() {
        assert_eq!(clock(Duration::from_secs(84)), "1:24");
        assert_eq!(clock(Duration::from_secs(5)), "0:05");
        assert_eq!(clock(Duration::from_secs(3729)), "1:02:09");
        assert_eq!(right_time(Duration::from_secs(84), Duration::from_secs(211), true), "-2:07");
        assert_eq!(right_time(Duration::from_secs(84), Duration::from_secs(211), false), "3:31");
        assert_eq!(right_time(Duration::from_secs(300), Duration::from_secs(211), true), "-0:00");
        assert_eq!(right_time(Duration::from_secs(3), Duration::ZERO, true), "");
    }

    #[test]
    fn views_and_sizes() {
        assert_eq!(view_of("stage", true), View::Stage);
        assert_eq!(view_of("stage", false), View::Cover);
        assert_eq!(view_of("lyrics", false), View::Cover);
        assert_eq!(view_of("disc", false), View::Disc);
        assert_eq!(view_of("nonsense", true), View::Lyrics);
        let mut v = View::Lyrics;
        for _ in 0..4 {
            assert_eq!(View::from_key(v.key()), v);
            v = v.next();
        }
        assert_eq!(v, View::Lyrics);
        assert_eq!(sizes("m", false), (13.0, 16.0));
        assert_eq!(sizes("l", true), (17.0, 22.0));
        assert_eq!(sizes("?", true), (15.5, 19.5));
    }

    #[test]
    fn the_wheel_seeks_inside_the_song() {
        let (d, s) = (Duration::from_secs(100), Duration::from_secs);
        assert_eq!(wheel_seek(s(50), d, 1.0, 5), s(55));
        assert_eq!(wheel_seek(s(3), d, -1.0, 5), s(0));
        assert_eq!(wheel_seek(s(98), d, 1.0, 5), d);
        assert_eq!(seek_step(0), 1);
        assert_eq!(seek_step(500), 60);
    }

    #[test]
    fn volume_and_nudge() {
        assert_eq!(vol_glyph(0.0), "\u{E74F}");
        assert_eq!(vol_glyph(0.5), "\u{E994}");
        assert_eq!(mute_toggle(0.6, 0.6), 0.0);
        assert_eq!(mute_toggle(0.0, 0.02), 0.1);
        assert_eq!(nudge_label(0), None);
        assert_eq!(nudge_label(250).as_deref(), Some("+0.25 s"));
        assert_eq!(nudge_label(500).as_deref(), Some("+0.5 s"));
        assert_eq!(nudge_label(-1500).as_deref(), Some("\u{2212}1.5 s"));
        assert_eq!(nudge(9_900, 250), 10_000);
        assert_eq!(nudge(-9_900, -250), -10_000);
    }

    #[test]
    fn the_sleep_timer() {
        let mut m = Sleep::Off;
        let mut seen = vec![];
        for _ in 0..5 {
            m = m.next();
            seen.push(m);
        }
        assert_eq!(seen, [Sleep::Minutes(15), Sleep::Minutes(30), Sleep::Minutes(60), Sleep::Song, Sleep::Off]);
        let s = Duration::from_secs;
        assert!(!sleep_due(Sleep::Off, s(0), true, s(0), s(0), "a", "a"));
        assert!(!sleep_due(Sleep::Minutes(15), s(10), true, s(0), s(100), "a", "a"));
        assert!(sleep_due(Sleep::Minutes(15), s(0), false, s(0), s(100), "a", "a"));
        assert!(!sleep_due(Sleep::Song, s(0), true, s(50), s(100), "a", "a"));
        assert!(sleep_due(Sleep::Song, s(0), true, s(99), s(100), "a", "a"));
        assert!(sleep_due(Sleep::Song, s(0), true, s(1), s(100), "b", "a"));
        assert!(!sleep_due(Sleep::Song, s(0), false, s(99), s(100), "a", "a"));
    }

    #[test]
    fn names_for_showing_and_copying() {
        assert_eq!(found_sub("Song", "Band", Some("Album")), "Band · Album");
        assert_eq!(found_sub("Song", "Band", Some("song")), "Band");
        assert_eq!(found_sub("Song", "Band", None), "Band");
        assert_eq!(stage_title("Song", ""), "Song");
        assert_eq!(stage_title("Song", "Band"), "Song · Band");
        assert_eq!(copy_name("Song", ""), "Song");
        assert_eq!(copy_name("Song", "Band"), "Song — Band");
        assert!(engine_url("brave").contains("brave"));
        assert!(engine_url("").contains("google"));
    }

    #[test]
    fn the_words_follow_and_scroll() {
        assert_eq!(follow_y(0.0, 20.0, 146.0, 0.38), (146.0f32 * 0.38 - 10.0).round());
        assert_eq!(follow_y(200.0, 20.0, 146.0, 0.38), (146.0f32 * 0.38 - 210.0).round());
        // the column stops with its first line at 40 % of the view, and its end there too
        assert_eq!(wheel_y(0.0, 10.0, 100.0, 500.0), 40.0);
        assert_eq!(wheel_y(0.0, -100.0, 100.0, 500.0), -460.0);
        assert_eq!(wheel_y(0.0, -100.0, 100.0, 20.0), 0.0);
    }

    #[test]
    fn the_soft_background_keeps_a_flat_colour_flat() {
        let (w, h) = (192usize, 192usize);
        let mut px = vec![0u8; w * h * 4];
        for p in px.chunks_mut(4) {
            p.copy_from_slice(&[10, 120, 240, 255]);
        }
        let (ow, oh, out) = soft_art(&px, w, h, [0.0, 0.0, 1.0, 1.0], 65).expect("a picture");
        assert_eq!((ow, oh), (96, 96));
        assert!(out.chunks(4).all(|p| p == [10, 120, 240, 255]));
        assert!(soft_art(&px, 2, 2, [0.0, 0.0, 1.0, 1.0], 65).is_none());
        // black bars cut away: only the middle half is used
        let (ow, oh, _) = soft_art(&px, w, h, [0.0, 0.25, 1.0, 0.5], 0).expect("a picture");
        assert_eq!((ow, oh), (96, 48));
    }

    #[test]
    fn a_box_blur_spreads_a_dot_and_keeps_its_light() {
        let (w, h) = (9usize, 1usize);
        let mut src = vec![0f32; w * 3];
        src[4 * 3] = 90.0;
        let mut dst = vec![0f32; w * 3];
        box_blur(&src, &mut dst, w, h, 1, true);
        assert_eq!(&[dst[9], dst[12], dst[15]], &[30.0, 30.0, 30.0]);
        assert_eq!(dst.iter().sum::<f32>(), 90.0);
    }

    #[test]
    fn the_meter_rises_with_sound_and_rests_without() {
        let mut m = Meter::default();
        for i in 0..30 {
            m.step(Some((0.8, 0.8)), i as f64 / 30.0);
        }
        assert!(m.level[2] > 0.7 && m.loud > 0.5 && m.beat > 0.5);
        assert!(m.level.iter().all(|l| (0.0..=1.2).contains(l)));
        for _ in 0..200 {
            m.rest(1.0 / 30.0);
        }
        assert!(m.resting());
        let mut steps = 0;
        m.advance(0.1, 0.0, &mut || {
            steps += 1;
            None
        });
        assert_eq!(steps, 3);
    }

    #[test]
    fn levels_blend_and_styles_cycle() {
        let l = [0.0, 1.0, 0.0, 1.0, 0.0];
        assert!((level_at(&l, 0.0) - 0.12).abs() < 1e-5);
        assert!((level_at(&l, 0.25) - 1.0).abs() < 1e-5);
        assert!((level_at(&l, 1.0) - 0.12).abs() < 1e-5);
        assert_eq!(wave_key("silk"), "silk");
        assert_eq!(wave_key("?"), "ribbon");
        assert_eq!(wave_next("ribbon", true), ("pillars", true));
        assert_eq!(wave_next("dots", true), ("dots", false));
        assert_eq!(wave_next("dots", false), ("ribbon", true));
        assert_eq!(wave_name("mirror", true), "Mirror");
        assert_eq!(wave_name("mirror", false), "Still");
    }

    #[test]
    fn the_mixer_keeps_its_order() {
        let app = |key: &str, active: bool, system: bool| pixo_audio::App { key: key.into(), active, is_system: system, ..Default::default() };
        let mut apps = vec![app("system", true, true), app("b.exe", false, false), app("c.exe", true, false), app("A.exe", false, false)];
        mixer_sort(&mut apps);
        assert_eq!(apps.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["c.exe", "A.exe", "b.exe", "system"]);
        let mut order = vec!["b.exe".to_string(), "gone.exe".to_string()];
        mixer_keep(&mut order, &apps);
        assert_eq!(order, ["b.exe", "c.exe", "A.exe", "system"]);
    }
}
