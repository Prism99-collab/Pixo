//! The tool loop's trail, the way Pixo 2 showed it: each step live with a spinner, then a check, the web pages
//! a step read listed under it, and once the reply is in, the steps folded into one "3 steps · web" chip and the
//! sources as site chips under the answer.
use super::*;
use pixo_kit::{fill_shape, stroke_shape, Theme};
use pixo_ui::{pt, rgb, Stroke, TextStyle};

/// Line marks in the streamed text (and, for `DONE`, in the saved reply, so the next turn knows what was done).
pub(super) const RUNNING: char = '◦';
pub(super) const DONE: char = '▸';
pub(super) const SOURCE: char = '↳';

const ROW: f32 = 22.;
const SOURCE_ROW: f32 = 30.;
const SOURCES_SHOWN: usize = 4;

#[derive(Debug, PartialEq)]
pub(super) struct Step<'a> {
    pub label: &'a str,
    pub outcome: &'a str,
    pub running: bool,
    pub sources: Vec<(&'a str, &'a str)>,
}

impl Step<'_> {
    pub(super) fn failed(&self) -> bool {
        ["Error", "The user declined", "No ", "Couldn't", "Could not"].iter().any(|p| self.outcome.starts_with(p))
    }
    fn web(&self) -> bool {
        ["Researching", "Searching", "Reading “http", "News", "Price history"].iter().any(|p| self.label.starts_with(p))
    }
}

fn mark(line: &str) -> Option<(char, &str)> {
    let mut c = line.trim().chars();
    let m = c.next().filter(|m| [RUNNING, DONE, SOURCE].contains(m))?;
    Some((m, c.as_str().trim()))
}

fn push<'a>(steps: &mut Vec<Step<'a>>, m: char, s: &'a str) {
    if m == SOURCE {
        if let (Some(step), Some((title, url))) = (steps.last_mut(), s.split_once('\t')) {
            step.sources.push((title.trim(), url.trim()));
        }
        return;
    }
    let (label, outcome) = s.split_once(" · ").unwrap_or((s, ""));
    steps.push(Step { label, outcome, running: m == RUNNING, sources: Vec::new() });
}

/// A saved reply: its leading step lines and the answer after them.
pub(super) fn leading(text: &str) -> (Vec<Step<'_>>, &str) {
    let mut steps = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim().is_empty() {
            let Some((m, s)) = mark(line) else { break };
            push(&mut steps, m, s);
        }
        at += line.len();
    }
    if steps.is_empty() {
        (steps, text)
    } else {
        (steps, text[at..].trim_start())
    }
}

/// The text streaming in: every step so far (a running one is replaced by its result) and the answer's words.
pub(super) fn live(text: &str) -> (Vec<Step<'_>>, std::borrow::Cow<'_, str>) {
    // The usual stream is plain text. Borrow it across animation frames.
    if !text.contains([RUNNING, DONE, SOURCE]) && !text.contains("```chart") {
        return (Vec::new(), std::borrow::Cow::Borrowed(text.trim()));
    }
    let mut steps: Vec<Step> = Vec::new();
    let mut rest = String::new();
    for line in text.split_inclusive('\n') {
        match mark(line) {
            Some((m, s)) => {
                if m == DONE && steps.last().is_some_and(|l| l.running) {
                    steps.pop();
                }
                push(&mut steps, m, s);
            }
            None => rest.push_str(line),
        }
    }
    // a chart's JSON isn't worth reading while it streams: it's drawn once the reply is in
    if let Some(at) = rest.find("```chart") {
        rest.truncate(at);
        rest.push_str(&format!("\n{}", t("Drawing the chart…")));
    }
    (steps, std::borrow::Cow::Owned(rest.trim().to_owned()))
}

/// The folded chip of a finished reply: "3 steps · web". Returns the height used.
pub(super) fn chip(ui: &mut Ui, th: &Theme, key: u64, steps: &[Step], open: &mut bool, area: Rect) -> f32 {
    let (x, y) = (area.x, area.y);
    let failed = steps.iter().any(Step::failed);
    let mut text = if steps.len() == 1 { format!("1 {}", t("step")) } else { format!("{} {}", steps.len(), t("steps")) };
    if steps.iter().any(Step::web) {
        text.push_str(" · web");
    }
    let font = th.text(11.5).semibold();
    let w = ui.cv.measure(&text, &font, 400.).w.ceil() + 52.;
    let r = rect(x, y, w, 24.);
    let hit = row_button(ui, th, key, r);
    if ui.visible(r) {
        fill_shape(ui, th, r, 12., th.accent.a(if hit.hovered { 0.2 } else { 0.12 }));
        stroke_shape(ui, th, r.inset(0.5), 12., th.accent.a(0.22), 1.);
        ui.cv.text(if *open { "\u{E70D}" } else { "\u{E76C}" }, rect(r.x + 8., r.y, 12., r.h), &TextStyle::icon(9., th.accent));
        ui.cv.text(&text, rect(r.x + 22., r.y, w - 40., r.h), &font.middle());
        let (icon, color) = if failed { ("\u{E7BA}", rgb(0xE3A008)) } else { ("\u{E73E}", rgb(0x3FB950)) };
        ui.cv.text(icon, rect(r.right() - 20., r.y, 14., r.h), &TextStyle::icon(11., color));
    }
    ui.tip(&hit, r, &t(if *open { "Hide the steps" } else { "Show the steps" }));
    if hit.clicked {
        *open = !*open;
        ui.animate();
    }
    let mut h = r.h + 8.;
    if *open {
        h += draw(ui, th, key, steps, rect(x, y + h, area.w, 0.)) + 4.;
    }
    h
}

/// Each step on its own row, with the pages it read under it. Returns the height used.
pub(super) fn draw(ui: &mut Ui, th: &Theme, key: u64, steps: &[Step], r: Rect) -> f32 {
    let mut y = r.y;
    for (i, s) in steps.iter().enumerate() {
        let row = rect(r.x, y, r.w, ROW);
        if ui.visible(row) {
            let dot = pt(row.x + 8., row.cy());
            if s.running {
                let turn = if ui.st.reduce_motion { 0. } else { (ui.st.time as f32 * 300.) % 360. };
                ui.cv.arc(dot, 6., turn, 270., th.accent, &Stroke::round(1.8));
                ui.wake_in(1. / 30.);
            } else {
                let (icon, color) = if s.failed() { ("\u{E711}", rgb(0xE5534B)) } else { ("\u{E73E}", rgb(0x3FB950)) };
                ui.cv.fill_circle(dot, 7., color.a(0.9));
                ui.cv.text(icon, rect(dot.x - 7., dot.y - 7., 14., 14.), &TextStyle::icon(8., rgb(0xFFFFFF)));
            }
            let font = th.text(12.).semibold().middle().trim();
            let label_w = ui.cv.measure(s.label, &font, row.w).w.ceil().min(row.w * 0.62);
            ui.cv.text(s.label, rect(row.x + 22., row.y, label_w, row.h), &font);
            let state = if s.running { t("Working…") } else { s.outcome.to_owned() };
            let color = if s.running { th.accent } else if s.failed() { rgb(0xE5534B) } else { rgb(0x3FB950) };
            ui.cv.text(&state, rect(row.x + 30. + label_w, row.y, row.w - label_w - 30., row.h), &TextStyle { color, ..th.text_dim(11.).middle().trim() });
        }
        y += ROW;
        for (j, (title, url)) in s.sources.iter().take(SOURCES_SHOWN).enumerate() {
            let line = rect(r.x + 22., y, r.w - 22., SOURCE_ROW - 2.);
            let hit = row_button(ui, th, pixo_ui::mix(key, (i * 64 + j) as u64 + 1), line);
            if ui.visible(line) {
                site_badge(ui, th, url, rect(line.x + 2., line.y + 5., 18., 18.));
                ui.cv.text(title, rect(line.x + 28., line.y, line.w - 30., 15.), &th.text(11.5).semibold().trim());
                ui.cv.text(&pixo_docs::web::domain(url), rect(line.x + 28., line.y + 14., line.w - 30., 13.), &th.text_dim(10.).trim());
            }
            ui.tip(&hit, line, url);
            if hit.clicked {
                open_link(url);
            }
            y += SOURCE_ROW;
        }
        if s.sources.len() > SOURCES_SHOWN {
            ui.cv.text(&format!("+{} {}", s.sources.len() - SOURCES_SHOWN, t("more")), rect(r.x + 50., y, r.w - 50., 16.), &TextStyle { color: th.accent, ..th.text(11.).middle() });
            y += 18.;
        }
    }
    y - r.y
}

/// The sites a reply used, as chips under it ("+3" past the room). Returns the height used.
pub(super) fn source_chips(ui: &mut Ui, th: &Theme, key: u64, sources: &[(String, String)], r: Rect) -> f32 {
    if sources.is_empty() {
        return 0.;
    }
    let font = th.text_dim(10.5).middle();
    let (mut x, mut y) = (r.x, r.y);
    for (i, (title, url)) in sources.iter().enumerate() {
        let site = pixo_docs::web::domain(url);
        let w = ui.cv.measure(&site, &font, 200.).w.ceil() + 34.;
        if x + w > r.right() && x > r.x {
            if y > r.y {
                ui.cv.text(&format!("+{}", sources.len() - i), rect(x, y, 30., 22.), &font);
                break;
            }
            x = r.x;
            y += 26.;
        }
        let chip = rect(x, y, w, 22.);
        let hit = row_button(ui, th, pixo_ui::mix(key, i as u64 + 1), chip);
        if ui.visible(chip) {
            fill_shape(ui, th, chip, 11., th.ink.a(if hit.hovered { 0.1 } else { 0.055 }));
            site_badge(ui, th, url, rect(chip.x + 5., chip.y + 4., 14., 14.));
            ui.cv.text(&site, rect(chip.x + 24., chip.y, w - 28., 22.), &font);
        }
        ui.tip(&hit, chip, title);
        if hit.clicked {
            open_link(url);
        }
        x += w + 6.;
    }
    y + 22. - r.y + 6.
}

/// A site's initial in a tinted circle (a stand-in for its icon, so nothing is fetched to draw the list).
fn site_badge(ui: &mut Ui, th: &Theme, url: &str, r: Rect) {
    let site = pixo_docs::web::domain(url);
    let name = site.trim_start_matches("www.");
    let hue = name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let colors = [0x5B9BD5, 0xED7D31, 0x70AD47, 0xA05EB5, 0x2BB3A3, 0xD9534F];
    let color = rgb(colors[(hue % colors.len() as u32) as usize]);
    ui.cv.fill_circle(pt(r.cx(), r.cy()), r.w / 2., color.a(0.85));
    let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    ui.cv.text(&letter, r, &TextStyle { color: rgb(0xFFFFFF), ..th.text(r.h * 0.55).semibold().center().middle() });
}

fn open_link(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        crate::search_page::launch(url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_steps_saved_and_streaming() {
        assert!(matches!(live("  Plain answer  ").1, std::borrow::Cow::Borrowed("Plain answer")));
        let saved = "▸ Researching “SOL price” · 5 sources · 6.2 s  \n▸ Price history “SOL” · Latest 142.1\n\nSOL rose **2%**.";
        let (steps, rest) = leading(saved);
        assert_eq!(steps.len(), 2);
        assert_eq!((steps[0].label, steps[0].outcome), ("Researching “SOL price”", "5 sources · 6.2 s"));
        assert!(steps[0].web() && !steps[0].failed());
        assert_eq!(rest, "SOL rose **2%**.");
        assert_eq!(leading("Just text").1, "Just text");

        let streaming = "\n◦ Researching “BTC”\n\n▸ Researching “BTC” · 2 sources\n↳ Bitcoin — Wikipedia\thttps://en.wikipedia.org/wiki/Bitcoin\n↳ Price\thttps://coinglass.com/x\n\n◦ Price history “BTC”\nHere ```chart\n{\"type\":";
        let (steps, rest) = live(streaming);
        assert_eq!(steps.len(), 2);
        assert!(!steps[0].running && steps[1].running);
        assert_eq!(steps[0].sources, vec![("Bitcoin — Wikipedia", "https://en.wikipedia.org/wiki/Bitcoin"), ("Price", "https://coinglass.com/x")]);
        assert!(rest.starts_with("Here") && !rest.contains('{'), "{rest}");
    }
}
