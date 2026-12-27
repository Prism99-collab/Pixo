//! The Settings page, compact, with "Ask Pixo" on top:
//!  • the top line holds the ask box on the left and the tabs (Display · Behaviour · Smart, updates, the gear) on the right;
//!  • typing in the box finds settings on every tab at once (by name, by what they do, by everyday words) and shows
//!    them as working switches;
//!  • Enter asks Pixo: one or two short lines from a real list of what Pixo has, never made up; when a setting does
//!    it, its switch is right there under the answer.
//! Esc clears the box and gives the keyboard back.

use std::sync::{Arc, Mutex};

use pixo_core::loc::t;
use pixo_core::settings::Settings;
use pixo_core::Wake;
use pixo_kit::theme::{name_of, next_key, valid_key};
use pixo_kit::{capsule, capsule_shell, capsule_width, circle_button, fill_shape, switch, Cmd, Cx, Page, Theme, Tone};
use pixo_ui::{id, mix, pt, rect, vk, white, Cursor, Ease, EditStyle, Id, Rect, TextStyle, Ui};

use crate::changed;
use crate::sections::{Section, Updates};

/// Why Pixo couldn't answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskError {
    /// No AI key yet.
    NoKey,
    TimedOut,
    Failed,
}

/// Asks the AI: (instructions, question) → its answer. Called on a background thread; may take seconds.
pub type Asker = Arc<dyn Fn(&str, &str) -> Result<String, AskError> + Send + Sync>;

const TABS: [&str; 3] = ["Display", "Behaviour", "Smart"];
const WAVES: [(&str, &str); 8] = [("ribbon", "Ribbon"), ("pillars", "Pillars"), ("bounce", "Bounce"), ("pulse", "Pulse"), ("mirror", "Mirror"), ("silk", "Silk"), ("spikes", "Spikes"), ("dots", "Dots")];
const ISLANDS: [(&str, &str); 4] = [("classic", "Classic"), ("horizon", "Horizon"), ("mercury", "Mercury"), ("eclipse", "Eclipse")];
const BREAKS: [i32; 4] = [45, 60, 90, 120];
const PAGE_TIP: &str = "Win+Alt+N opens the notch · drag sideways or swipe the touchpad to change page";
/// An answer that hasn't come by now isn't coming.
const ASK_SECONDS: f64 = 25.0;

struct Entry {
    label: &'static str,
    hint: &'static str,
    tab: usize,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
}

macro_rules! sw {
    ($tab:expr, $label:expr, $hint:expr, $f:ident) => {
        Entry { label: $label, hint: $hint, tab: $tab, get: |s| s.$f, set: |s, v| s.$f = v }
    };
}

/// Every switch of the page, in the order its tab shows them.
static ENTRIES: [Entry; 29] = [
    sw!(0, "Minimal when idle", "", minimal_when_idle),
    sw!(0, "Slim over windows", "", slim_over_windows),
    sw!(0, "Music activity", "", show_media_activity),
    sw!(0, "Hide in full screen", "", hide_in_fullscreen),
    sw!(0, "FPS in games", "", game_stats),
    sw!(0, "Battery mode", "", eco_on_battery),
    sw!(1, "Open at top edge", "", hover_to_open),
    sw!(1, "Drop files on the notch", "", shelf_drop),
    sw!(1, "Notification alerts", "", notification_alerts),
    sw!(1, "System alerts", "", system_alerts),
    sw!(1, "App launch alerts", "", app_launch_alerts),
    sw!(1, "“Copied” alerts", "", clipboard_alerts),
    sw!(1, "Lock the notch", "", locked),
    sw!(1, "Always keep running", "", keep_running),
    sw!(1, "Start with Windows", "", start_with_windows),
    sw!(1, "Companion", "", face_companion),
    sw!(1, "Face in the notch", "", notch_face),
    sw!(1, "Compact when resting", "", compact_when_resting),
    sw!(1, "Face sounds", "", face_sounds),
    sw!(1, "Interface sounds", "", ui_sounds),
    sw!(1, "Tips from Pixo", "", face_tips),
    sw!(1, "Tuck pills into the notch", "", tuck_pills),
    sw!(2, "Battery drain", "Spots apps eating power", smart_battery_drain),
    sw!(2, "Bad connection", "Shaky Wi-Fi before your calls", smart_connection),
    sw!(2, "Charge reminder", "When ~45 min are left", smart_charge_reminder),
    sw!(2, "Downloads tidy-up", "Weekly, if it's over 5 GB", smart_downloads),
    sw!(2, "Break reminder", "After long stretches of work", smart_breaks),
    sw!(2, "Overload warnings", "CPU, GPU, memory, heat · Settings", strain_warnings),
    sw!(2, "Meeting mode", "Camera on: pause music, quiet", meeting_mode),
];

#[derive(Clone, Copy)]
enum Cell {
    Switch(usize),
    Wave,
    Theme,
    Island,
}

/// The Display tab, left to right, top to bottom: the chips sit among the switches.
const DISPLAY: [Cell; 9] = [Cell::Switch(0), Cell::Switch(1), Cell::Switch(2), Cell::Wave, Cell::Switch(3), Cell::Switch(4), Cell::Theme, Cell::Switch(5), Cell::Island];

// everyday words for what the settings do
const WORDS: [(&str, &str); 20] = [
    ("sound sounds voice audio noise mute quiet", "Face sounds"),
    ("face character mascot eyes cute", "Face in the notch"),
    ("startup boot login sign in autostart launch windows", "Start with Windows"),
    ("crash restart closes keep alive background", "Always keep running"),
    ("battery power saver laptop energy", "Battery mode"),
    ("fullscreen full screen movie video game hide", "Hide in full screen"),
    ("fps frames game performance", "FPS in games"),
    ("hover edge open mouse top", "Open at top edge"),
    ("drop drag file files shelf", "Drop files on the notch"),
    ("notification notifications messages popups alert", "Notification alerts"),
    ("copied clipboard copy", "“Copied” alerts"),
    ("lock locked frozen click", "Lock the notch"),
    ("small shrink compact tiny rest idle", "Compact when resting"),
    ("pills bubbles islands side mic camera", "Tuck pills into the notch"),
    ("thin bar minimal slim line", "Minimal when idle"),
    ("tabs browser windows slim title", "Slim over windows"),
    ("music spotify song player artwork", "Music activity"),
    ("companion girl swing hacker", "Companion"),
    ("apps opening launch app", "App launch alerts"),
    ("system cpu heat usb", "System alerts"),
];

/// The settings a question finds, best first, five at most.
fn match_settings(query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    // little words say nothing about a setting ("do" is in "windows", "the" in "the notch")
    const SMALL: [&str; 12] = ["the", "how", "and", "for", "can", "you", "not", "get", "why", "does", "what", "with"];
    let words: Vec<&str> = q.split([' ', ',', '?', '.', '!', '\'']).filter(|w| w.chars().count() > 2 && !SMALL.contains(w)).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(usize, i32)> = Vec::new();
    for (i, e) in ENTRIES.iter().enumerate() {
        let (label, hint, local) = (e.label.to_lowercase(), e.hint.to_lowercase(), t(e.label).to_lowercase());
        let everyday = WORDS.iter().find(|w| w.1 == e.label).map(|w| w.0).unwrap_or("");
        let mut score = 0;
        for w in &words {
            if label.contains(w) || local.contains(w) {
                score += 3;
            } else if everyday.split(' ').any(|x| x.starts_with(w) || w.starts_with(x) && x.len() > 3) {
                score += 2;
            } else if hint.contains(w) {
                score += 1;
            }
        }
        if score > 0 {
            found.push((i, score));
        }
    }
    found.sort_by(|a, b| b.1.cmp(&a.1)); // (stable: equals keep the page's order)
    found.into_iter().take(5).map(|f| f.0).collect()
}

/// An answer as it's shown, and the settings it names with `[[setting:Name]]`.
fn read_answer(raw: &str) -> (String, Vec<usize>) {
    let mut text = String::with_capacity(raw.len());
    let mut tags = Vec::new();
    let mut rest = raw;
    while let Some(at) = rest.find("[[setting:") {
        let Some(len) = rest[at..].find("]]") else { break };
        text.push_str(rest[..at].trim_end());
        let name = rest[at + 10..at + len].trim();
        if let Some(i) = ENTRIES.iter().position(|e| e.label.eq_ignore_ascii_case(name)) {
            if !tags.contains(&i) {
                tags.push(i);
            }
        }
        rest = &rest[at + len + 2..];
    }
    text.push_str(rest);
    (text.replace("**", "").trim().to_string(), tags)
}

/// What Pixo really has (its settings with their state, keys, gestures), so the answer is never made up.
fn help_prompt(s: &Settings) -> String {
    let mut p = String::with_capacity(4096);
    p.push_str("You are Pixo's help, inside its Settings page. Pixo is a notch app at the top of the Windows screen. Answer how to do what the user asks, in the user's language.\n");
    p.push_str("The user is ON the Settings page already: never tell them to open Settings. When a setting does it, its switch is shown right under your answer, so just say what it does and that they can flip it below (e.g. \"Turn on Companion below: a little character drops by on a swing.\").\n");
    p.push_str("Rules: one or two short sentences, 30 words at most, plain words, no lists, no markdown, no greeting. Use ONLY the facts below. If a setting below does it, name it exactly and end with [[setting:<its exact name>]]. If it isn't in the facts, say it's not something Pixo has, or point to Settings (the gear on this page) if it may be there. Never invent buttons, keys or preferences.\n\n");
    p.push_str("SETTINGS (name: on/off · tab · what it does):\n");
    for e in &ENTRIES {
        p.push_str(&format!("- {}: {} · {}{}\n", e.label, if (e.get)(s) { "on" } else { "off" }, TABS[e.tab], if e.hint.is_empty() { String::new() } else { format!(" · {}", e.hint) }));
    }
    p.push_str("- Theme: the theme chip on the Display tab moves to the next theme (Original, Neon, and glass themes).\n");
    p.push_str("- Break reminder every N minutes: chips on the Smart tab.\n\n");
    p.push_str("HOW PIXO WORKS:\n");
    p.push_str("- Open the notch: move the mouse to the top edge over it (if Open at top edge is on), or press Win+Alt+N.\n");
    p.push_str("- Pages (open notch): Home, Hardware, Tools, Clipboard & Files, Colors, Settings, Calls, Flow, Search, Terminal, Converter, Weather, AI usage, Music, Downloads, Phone, Toolbox. Users can reorder and hide pages. Change page by dragging sideways, swiping the touchpad, or the dots at the bottom.\n");
    p.push_str("- Search: Alt+Space (the key can be changed in Settings). In the search, Tab opens the AI chat; Ctrl+N starts a new chat.\n");
    p.push_str("- Files: drop a file on the notch to keep it on the shelf (Clipboard & Files page); drag it out to use it.\n");
    p.push_str("- The face in the notch: click it to poke it, right-click it for another hat. Its hat can also be chosen in Settings.\n");
    p.push_str("- The buttons at the top right of the open notch: desktop icons on/off, the theme, the lock, full Settings and optional Search. A locked notch ignores the mouse.\n");
    p.push_str("- Settings (the gear on this page, or the tray icon's menu): language, colours, which pages show, shortcuts, the face's hat, the companion's size, the AI's key and provider.\n");
    p.push_str("- Quit Pixo: the tray icon's menu, Exit.\n");
    p
}

fn wave_name(s: &Settings) -> &'static str {
    if !s.animated_visualizer {
        return "Still";
    }
    WAVES.iter().find(|w| w.0 == s.music_wave).unwrap_or(&WAVES[0]).1
}

/// Ribbon › Pillars › … › Dots › Still › Ribbon.
fn next_wave(s: &mut Settings) {
    if !s.animated_visualizer {
        s.animated_visualizer = true;
        s.music_wave = WAVES[0].0.into();
        return;
    }
    let at = WAVES.iter().position(|w| w.0 == s.music_wave).unwrap_or(0);
    if at == WAVES.len() - 1 {
        s.animated_visualizer = false;
    } else {
        s.music_wave = WAVES[at + 1].0.into();
    }
}

fn island_at(s: &Settings) -> usize {
    ISLANDS.iter().position(|w| w.0 == s.island_style).unwrap_or(0)
}

fn theme_key(s: &Settings) -> &'static str {
    if s.neon {
        "neon"
    } else {
        valid_key(&s.theme)
    }
}

fn next_theme(s: &mut Settings) {
    let key = next_key(theme_key(s));
    s.theme = key.into();
    s.neon = key == "neon";
}

enum Answer {
    None,
    Thinking { since: f64 },
    Done { text: String, tags: Vec<usize>, at: f64 },
}

pub struct SettingsPage {
    wake: Wake,
    asker: Option<Asker>,
    tab: usize,
    ask: String,
    answer: Answer,
    /// Which question is being answered (an older one's answer is dropped), and the answer when it lands.
    turn: u64,
    landed: Arc<Mutex<Option<(u64, Result<String, AskError>)>>>,
    typing: bool,
    left: bool,
    section: Section,
    updates: Updates,
    replies: String,
}

impl SettingsPage {
    pub fn new(wake: Wake) -> SettingsPage {
        SettingsPage { wake, asker: None, tab: 0, ask: String::new(), answer: Answer::None, turn: 0, landed: Arc::new(Mutex::new(None)), typing: false, left: false, section: Section::Main, updates: Updates::default(), replies: String::new() }
    }

    /// Who answers "Ask Pixo" (without one, the page says to connect the AI first).
    pub fn set_asker(&mut self, asker: Asker) {
        self.asker = Some(asker);
    }

    /// The page on a tab (0 Display, 1 Behaviour, 2 Smart) with this typed in its box: for pictures and tests.
    pub fn sample(mut self, tab: usize, typed: &str, answer: Option<&str>) -> SettingsPage {
        self.tab = tab.min(2);
        self.ask = typed.to_string();
        if let Some(a) = answer {
            let (text, tags) = read_answer(a);
            self.answer = Answer::Done { text, tags, at: -1.0 };
        }
        self
    }

    fn start_ask(&mut self, ui: &mut Ui, s: &Settings) {
        self.turn += 1;
        self.answer = Answer::Thinking { since: ui.st.time };
        let (turn, landed, wake) = (self.turn, self.landed.clone(), self.wake.clone());
        let Some(asker) = self.asker.clone() else {
            if let Ok(mut l) = self.landed.lock() {
                *l = Some((turn, Err(AskError::NoKey)));
            }
            return;
        };
        let (prompt, question) = (help_prompt(s), self.ask.trim().to_string());
        let spawned = std::thread::Builder::new().name("settings-ask".into()).spawn(move || {
            let answer = asker(&prompt, &question);
            if let Ok(mut l) = landed.lock() {
                *l = Some((turn, answer));
            }
            wake();
        });
        if spawned.is_err() {
            if let Ok(mut l) = self.landed.lock() {
                *l = Some((turn, Err(AskError::Failed)));
            }
        }
    }

    fn take_answer(&mut self, ui: &mut Ui) {
        let Answer::Thinking { since } = self.answer else { return };
        let mut got = self.landed.lock().ok().and_then(|mut l| l.take()).filter(|(turn, _)| *turn == self.turn).map(|(_, a)| a);
        if got.is_none() {
            let left = ASK_SECONDS - (ui.st.time - since);
            if left > 0.0 {
                ui.wake_in(left);
                return;
            }
            self.turn += 1; // (whatever comes later is too late)
            got = Some(Err(AskError::TimedOut));
        }
        let raw = match got {
            Some(Ok(text)) if !text.trim().is_empty() => text,
            Some(Err(AskError::NoKey)) => t("Connect the AI first: open the search (Alt+Space), press Tab, and add a free key."),
            Some(Err(AskError::TimedOut)) => t("No answer in time. Try again in a moment."),
            _ => t("Couldn't answer right now. Try again in a moment."),
        };
        let (text, tags) = read_answer(&raw);
        self.answer = Answer::Done { text, tags, at: ui.st.time };
        ui.animate();
    }

    fn forget_answer(&mut self) {
        self.turn += 1;
        self.answer = Answer::None;
    }

    fn release_keyboard(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if ui.st.focus == id("settings.ask") || ui.st.focus == id("settings.replies") {
            ui.set_focus(0);
        }
        if self.typing {
            self.typing = false;
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::HoldOpen(false));
        }
    }
}

/// The switch at four fifths of its size, its right edge at `right`. True when clicked.
fn small_switch(ui: &mut Ui, th: &Theme, wid: Id, right: f32, cy: f32, on: bool) -> bool {
    let r = Rect::centered(pt(right - 14.4, cy), 36.0, 21.0);
    ui.push_zoom(0.8, r.center());
    let clicked = switch(ui, th, wid, r, on);
    ui.pop();
    clicked
}

fn flip(cx: &mut Cx, i: usize) {
    let e = &ENTRIES[i];
    let on = !(e.get)(cx.settings);
    (e.set)(cx.settings, on);
    // the shell acts on what changed: the lock, start with Windows, keep running, the FPS helper, the face
    changed(cx);
    pixo_sound::play(if on { "On" } else { "Off" });
}

/// A switch in its tab's cell: the name, then the switch.
fn switch_cell(ui: &mut Ui, cx: &mut Cx, cell: Rect, i: usize, size: f32) {
    let (th, e) = (cx.th, &ENTRIES[i]);
    let on = (e.get)(cx.settings);
    let text = rect(cell.x, cell.y, cell.w - 36.0, cell.h);
    let label = t(e.label);
    let label_hit = ui.interact(mix(id("settings.name"), i as u64), text);
    if label_hit.hovered { ui.cursor(Cursor::Hand); }
    if !th.is_neon() {
        let over = cx.current && ui.contains_mouse(cell);
        let k = ui.fade(mix(id("settings.highlight"), i as u64), over, 0.12);
        if k > 0.001 {
            let plate = rect(cell.x - 5., cell.y + 2., cell.w + 10., cell.h - 4.);
            pixo_kit::faded_surface(ui, plate, th.accent, k * 0.11, false);
        }
    }
    if e.hint.is_empty() {
        let st = th.text(size).middle().trim();
        // a name cut short says itself in full
        if ui.cv.measure(&label, &st, f32::INFINITY).w > text.w {
            let resp = &label_hit;
            ui.tip(resp, text, &label);
        }
        ui.cv.text(&label, text, &st);
    } else {
        let hint = t(e.hint);
        // Leave the destination suffix in the tooltip. It truncated the
        // actual list of readings in the two-column Smart tab.
        let summary = hint.split_once(" · ").map_or(hint.as_str(), |(main, _)| main);
        ui.tip(&label_hit, text, &format!("{label}\n{hint}"));
        ui.cv.text(&label, rect(text.x, cell.cy() - 15.5, text.w, 16.0), &th.text(12.0).semibold().trim());
        ui.cv.text(summary, rect(text.x, cell.cy() + 1.5, text.w, 14.0), &th.text_dim(10.0).trim());
    }
    if small_switch(ui, th, mix(id("settings.switch"), i as u64), cell.right(), cell.cy(), on) || label_hit.clicked {
        flip(cx, i);
    }
}

/// A chip that shows a choice and moves to the next one. True when clicked.
fn chip_cell(ui: &mut Ui, th: &Theme, cell: Rect, wid: Id, label: &str, value: &str) -> bool {
    let value = format!("{}  ›", t(value));
    let w = capsule_width(ui, th, &value).max(72.).min(cell.w - 40.0);
    ui.cv.text(&t(label), rect(cell.x, cell.y, cell.w - w - 8.0, cell.h), &th.text(12.5).middle().trim());
    capsule(ui, th, wid, rect(cell.right() - w, cell.cy() - 11.0, w, 22.0), &value, Tone::Plain).clicked
}

/// A found setting as a short row: its name, its tab, its switch (the same setting as on its tab).
fn found_row(ui: &mut Ui, cx: &mut Cx, row: Rect, i: usize) {
    let (th, e) = (cx.th, &ENTRIES[i]);
    let on = (e.get)(cx.settings);
    let cell = row.inset_xy(8.0, 0.0);
    let tab = t(TABS[e.tab]);
    let tab_st = th.text_dim(11.0).middle().right();
    let tw = ui.cv.measure(&tab, &tab_st, f32::INFINITY).w.ceil();
    let names = rect(cell.x, cell.y, cell.w - 44.0, cell.h);
    let label = ui.interact(mix(id("settings.found.name"), i as u64), row.with_w(row.w - 38.));
    if label.hovered { ui.cursor(Cursor::Hand); }
    let hover = ui.fade(mix(id("settings.found.hover"), i as u64), label.hovered, 0.12);
    if hover > 0.001 {
        fill_shape(ui, th, row.inset_xy(0., 1.), 6., th.accent.a(0.11 * hover));
    }
    ui.cv.text(&tab, names, &tab_st);
    ui.cv.text(&t(e.label), names.with_w(names.w - tw - 8.0), &th.text(12.0).medium().middle().trim());
    if small_switch(ui, th, mix(id("settings.found"), i as u64), cell.right(), cell.cy(), on) || label.clicked {
        flip(cx, i);
    }
}

impl Page for SettingsPage {
    fn open_section(&mut self, name: &str, settings: &Settings) {
        self.section = Section::from_name(name);
        self.left = true;
        self.ask.clear();
        self.forget_answer();
        if self.section == Section::Calls {
            self.replies = settings.call_replies.join("\n");
        }
    }

    fn hidden(&mut self) {
        self.left = true;
    }

    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let neon = th.is_neon();
        let side = if neon { 14.0 } else { 16.0 };
        let body = r.margin(side, 0.0, side, 3.0);
        let ask_id = id("settings.ask");
        if std::mem::take(&mut self.left) || (!cx.current && self.typing) {
            // the page was left with the box in use: the keyboard goes back
            self.release_keyboard(ui, cx);
        }
        if self.section != Section::Main {
            let back = match self.section {
                Section::Appearance => crate::appearance::draw(ui, cx, body),
                Section::Updates => self.updates.draw(ui, cx, body, &self.wake),
                Section::Calls => crate::sections::calls(ui, cx, body, &mut self.replies, &mut self.typing),
                Section::Main => unreachable!(),
            };
            if back {
                self.release_keyboard(ui, cx);
                self.section = Section::Main;
                ui.animate();
            }
            return;
        }
        self.take_answer(ui);

        // ── the top line: the ask box, the tabs, updates, the gear
        let head = rect(body.x, body.y, body.w, 34.0);
        let mut x = head.right();
        let mut shortcut = |ui: &mut Ui, cx: &mut Cx, x: &mut f32, name: &str, glyph: &str, hint: &str, section: &str| {
            *x -= 25.0;
            let b = rect(*x, head.cy() - 12.0, 25.0, 24.0);
            let resp = capsule_shell(ui, th, id(name), b, Tone::Plain);
            ui.cv.text(glyph, b, &TextStyle::icon(11.0, th.ink));
            ui.tip(&resp, b, &t(hint));
            if resp.clicked {
                self.release_keyboard(ui, cx);
                cx.cmds.push(Cmd::OpenPrefs(section.to_string()));
            }
            *x -= if neon { 2.0 } else { 5.0 };
        };
        shortcut(ui, cx, &mut x, "settings.prefs", "\u{E713}", "Settings…", "");
        shortcut(ui, cx, &mut x, "settings.updates", "\u{E895}", "Updates", "updates");

        // the tabs: one track, the highlight slides to the one that's on
        let labels: Vec<String> = TABS.iter().map(|n| t(n)).collect();
        let tab_st = th.text(11.0).center().middle();
        let mut widths: Vec<f32> = labels.iter().map(|l| (ui.cv.measure(l, &tab_st.semibold(), f32::INFINITY).w + 16.0).ceil()).collect();
        // Keep room for the edit field even with longer translations.
        let available = x - head.x - 146.;
        let scale = (available / widths.iter().sum::<f32>()).min(1.);
        for width in &mut widths { *width *= scale; }
        let track = rect(x - widths.iter().sum::<f32>() - 2.0, head.cy() - 13.5, widths.iter().sum::<f32>(), 27.0);
        let mut tx = track.x;
        let mut go_tab = pixo_kit::wheel_selection(ui, id("settings.tabs"), track, labels.len(), self.tab);
        let tabs_motion = pixo_kit::TabStrip::new(th, id("settings.tabs"), track, self.tab);
        for (i, label) in labels.iter().enumerate() {
            let cell = rect(tx, track.y, widths[i], track.h);
            tx += widths[i];
            let resp = ui.interact(mix(id("settings.tab"), i as u64), cell);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            let on = i == self.tab;
            let mut st = if on { tab_st.semibold() } else { tab_st };
            let tint = pixo_kit::tab_tint(th, i);
            let k = ui.fade(mix(id("settings.tab.hover"), i as u64), resp.hovered && !on, 0.11);
            st.color = if on { th.ink } else { th.ink.mix(tint, 0.27).fade(0.88 + k * 0.12) };
            tabs_motion.draw(ui, i, cell, tint, k);
            ui.cv.text(label, cell.offset(0., -0.5), &st.trim());
            if resp.clicked {
                go_tab = Some(i);
                ui.animate();
            }
        }

        // the ask box
        let pill = rect(head.x, head.cy() - 13.0, track.x - 8.0 - head.x, 26.0);
        let focused = ui.has_focus(ask_id);
        let glow = ui.fade(id("settings.ask.glow"), focused, 0.12);
        ui.cv.fill_rrect(pill, 8., th.ink.a(0.075));
        ui.cv.stroke_rrect(pill.inset(0.5), 7.5, th.ink.mix(th.accent, glow * 0.75).a(0.09 + glow * 0.65), 1.);
        // Pixo's eyes (the face itself belongs to the notch's face; here it only says whose box this is)
        let thinking = matches!(self.answer, Answer::Thinking { .. });
        let eye_h = if thinking { 2.0 } else { 6.0 };
        for dx in [0.0, 6.0] {
            ui.cv.fill_rrect(rect(pill.x + 8.0 + dx, pill.cy() - eye_h / 2.0, 3.0, eye_h), 1.5, th.accent.mix(th.ink, if focused { 0.0 } else { 0.35 }));
        }
        let has_text = !self.ask.is_empty();
        let field = rect(pill.x + 22.0, pill.y, pill.w - 22.0 - if has_text { 24.0 } else { 6.0 }, pill.h);
        if focused && ui.take_key(vk::ESCAPE, false, false) {
            self.ask.clear();
            self.forget_answer();
            self.release_keyboard(ui, cx);
        }
        let hint = t("Ask Pixo or find a setting");
        let mut style = EditStyle::new(th.text(11.0)).placeholder(&hint);
        style.placeholder_color = th.dim;
        style.selection = th.accent.a(0.4);
        style.caret = th.ink;
        let was_empty = self.ask.trim().is_empty();
        let edit = ui.edit(ask_id, field, &mut self.ask, &style);
        if !edit.focused && !has_text {
            // The edit owns this hit area. A second widget here would steal its click.
            let resp = pixo_ui::Response { id: ask_id, hovered: ui.contains_mouse(field), ..Default::default() };
            ui.tip(&resp, pill, &t(PAGE_TIP));
        }
        if edit.gained_focus {
            self.typing = true;
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        if edit.changed {
            self.forget_answer();
            if was_empty != self.ask.trim().is_empty() {
                ui.tween_restart(id("settings.in"), 0.0);
            }
        }
        if edit.submitted && self.ask.trim().chars().count() > 1 {
            self.start_ask(ui, cx.settings);
        }
        if has_text {
            let c = rect(pill.right() - 24.0, pill.cy() - 11.0, 22.0, 22.0);
            let resp = circle_button(ui, th, id("settings.ask.clear"), c, "\u{E711}", 10.0);
            ui.tip(&resp, c, &t("Clear"));
            if resp.clicked {
                self.ask.clear();
                self.forget_answer();
                ui.set_focus(ask_id);
                ui.tween_restart(id("settings.in"), 0.0);
            }
        }
        if let Some(i) = go_tab {
            if !self.ask.is_empty() {
                self.ask.clear();
                self.forget_answer();
                ui.tween_restart(id("settings.in"), 0.0);
            }
            if i != self.tab {
                self.tab = i;
                ui.tween_restart(id("settings.in"), 0.0);
                pixo_sound::play("Pick");
            }
        }

        // ── under it: the tab's switches, or what the box found
        let area = rect(body.x, head.bottom(), body.w, body.bottom() - head.bottom());
        let arrive = ui.tween(id("settings.in"), 1.0, 0.15, Ease::OutCubic);
        ui.push_alpha(0.55 + 0.45 * arrive);
        ui.push_offset(0.0, 4.0 * (1.0 - arrive));
        if !self.ask.trim().is_empty() {
            self.draw_found(ui, cx, area.margin(0.0, 4.0, 0.0, 0.0));
        } else {
            let split_bottom = if self.tab == 2 { 40.0 } else { 6.0 };
            ui.cv.fill_rect(rect(area.cx() - 0.5, area.y + 6.0, 1.0, area.h - 6.0 - split_bottom), th.line);
            match self.tab {
                0 => {
                    for (n, cell) in DISPLAY.iter().enumerate() {
                        let c = rect(area.x + (n % 2) as f32 * area.w / 2.0, area.y + 2.0 + (n / 2) as f32 * 35.0, area.w / 2.0, 35.0).inset_xy(9.0, 0.0);
                        match cell {
                            Cell::Switch(i) => switch_cell(ui, cx, c, *i, 12.5),
                            Cell::Wave => {
                                if chip_cell(ui, th, c, id("settings.wave"), "Visualizer", wave_name(cx.settings)) {
                                    next_wave(cx.settings);
                                    changed(cx);
                                    pixo_sound::play("Tap");
                                }
                            }
                            Cell::Theme => {
                                if chip_cell(ui, th, c, id("settings.theme"), "Theme", name_of(theme_key(cx.settings))) {
                                    next_theme(cx.settings);
                                    changed(cx);
                                    pixo_sound::play("Spin");
                                }
                            }
                            Cell::Island => {
                                if chip_cell(ui, th, c, id("settings.island"), "Island", ISLANDS[island_at(cx.settings)].1) {
                                    cx.settings.island_style = ISLANDS[(island_at(cx.settings) + 1) % ISLANDS.len()].0.into();
                                    changed(cx);
                                    pixo_sound::play("Tap");
                                }
                            }
                        }
                    }
                }
                1 => {
                    for n in 0..16 {
                        let c = rect(area.x + (n % 2) as f32 * area.w / 2.0, area.y + 2.0 + (n / 2) as f32 * 22.0, area.w / 2.0, 22.0).inset_xy(9.0, 0.0);
                        switch_cell(ui, cx, c, 6 + n, 11.5);
                    }
                }
                _ => {
                    let rows = rect(area.x, area.y, area.w, area.h - 36.0);
                    for n in 0..7 {
                        let c = rows.col(n % 2, 2, 0.0).row(n / 2, 4, 0.0).inset_xy(9.0, 0.0);
                        switch_cell(ui, cx, c, 22 + n, 12.0);
                    }
                    let bar = rect(area.x, rows.bottom() + 2.0, area.w, 30.0);
                    fill_shape(ui, th, bar, th.radius(10.0), white(0.07));
                    let mut bx = bar.right() - 6.0;
                    for (n, minutes) in BREAKS.iter().enumerate().rev() {
                        let label = format!("{minutes}m");
                        let w = capsule_width(ui, th, &label);
                        bx -= w;
                        let on = cx.settings.break_minutes == *minutes;
                        if capsule(ui, th, mix(id("settings.break"), n as u64), rect(bx, bar.cy() - 12.0, w, 24.0), &label, if on { Tone::Accent } else { Tone::Plain }).clicked && !on {
                            cx.settings.break_minutes = *minutes;
                            changed(cx);
                            pixo_sound::play("Pick");
                        }
                        bx -= 4.0;
                    }
                    ui.cv.text(&t("Break reminder every"), rect(bar.x + 12.0, bar.y, bx - bar.x - 16.0, bar.h), &th.text_dim(11.5).middle().trim());
                }
            }
        }
        ui.pop();
        ui.pop();
    }
}

impl SettingsPage {
    /// What's typed: the settings it finds, on every tab, as switches; after Enter, Pixo's answer over them.
    fn draw_found(&mut self, ui: &mut Ui, cx: &mut Cx, area: Rect) {
        let th = cx.th;
        let sid = id("settings.found.scroll");
        let o = ui.scroll_begin(sid, area);
        let mut y = o.y;
        match &self.answer {
            Answer::None => {
                let found = match_settings(&self.ask);
                for i in &found {
                    found_row(ui, cx, rect(o.x, y, area.w, 29.0), *i);
                    y += 29.0;
                }
                if found.is_empty() {
                    let center = area.cy();
                    ui.cv.text(&t("No setting by that name"), rect(o.x, center - 22., area.w, 22.), &th.text(13.).semibold().center().middle().trim());
                    y = center;
                }
                if self.ask.trim().chars().count() > 1 {
                    let foot = format!("↵  {}", t("Ask Pixo"));
                    let st = th.text_dim(11.).middle().trim();
                    let st = if found.is_empty() { st.center() } else { st };
                    ui.cv.text(&foot, rect(o.x + 8., y + 4., area.w - 16., 18.), &st);
                    y += 24.;
                }
            }
            answer => {
                let (text, tags, fade): (String, &[usize], f32) = match answer {
                    Answer::Done { text, tags, at } => (text.clone(), tags, if *at < 0.0 { 1.0 } else { ((ui.st.time - at) / 0.22).clamp(0.0, 1.0) as f32 }),
                    _ => (t("Thinking…"), &[], 0.6),
                };
                if fade < 1.0 && !tags.is_empty() || matches!(answer, Answer::Done { .. }) && fade < 1.0 {
                    ui.animate();
                }
                let st = th.text(11.5).wrap().line_height(16.0);
                let h = ui.cv.measure(&text, &st, area.w - 20.0).h.max(16.0) + 16.0;
                let card = rect(o.x, y + 2.0, area.w, h);
                ui.cv.fill_rrect(card, 10., white(0.075));
                ui.cv.push_alpha(fade);
                ui.cv.text(&text, card.inset_xy(10.0, 8.0), &st);
                ui.cv.pop();
                y = card.bottom() + 4.0;
                for i in tags {
                    found_row(ui, cx, rect(o.x, y, area.w, 29.0), *i);
                    y += 29.0;
                }
            }
        }
        ui.scroll_end(sid, area, y - o.y, &th.faint.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(q: &str) -> Vec<&'static str> {
        match_settings(q).into_iter().map(|i| ENTRIES[i].label).collect()
    }

    #[test]
    fn ask_field_owns_the_click_even_with_its_hint_visible() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(440, 216, 1.).unwrap();
        let mut settings = Settings::default();
        let th = pixo_kit::Theme::from_settings(&settings, 12);
        let mut page = SettingsPage::new(pixo_core::no_wake());
        let mut menu = pixo_kit::Menu::default();
        let mut cmds = Vec::new();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.mouse_in = true;
        input.mouse = pixo_ui::pt(85., 17.);
        for frame in 0..6 {
            input.pressed[0] = frame == 3;
            input.down[0] = frame == 3;
            input.released[0] = frame == 4;
            input.focused = frame >= 4;
            if frame == 5 { input.text = "battery".into(); }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, frame as f64);
            let mut cx = Cx { th: &th, settings: &mut settings, cmds: &mut cmds, menu: &mut menu, current: true };
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert!(cmds.iter().any(|c| matches!(c, Cmd::WantKeyboard(true))));
        assert_eq!(page.ask, "battery");
        assert!(!match_settings(&page.ask).is_empty());
    }

    #[test]
    fn shortcuts_switch_sections_without_stale_search() {
        let mut p = SettingsPage::new(pixo_core::no_wake()).sample(1, "volume", None);
        let s = Settings::default();
        p.open_section("Calls", &s);
        assert_eq!(p.section, Section::Calls);
        assert_eq!(p.replies, s.call_replies.join("\n"));
        p.open_section("updates", &s);
        assert_eq!(p.section, Section::Updates);
        assert!(p.ask.is_empty());
        p.open_section("", &s);
        assert_eq!(p.section, Section::Main);
    }

    #[test]
    fn the_tabs_hold_what_the_page_lays_out() {
        assert_eq!(ENTRIES.iter().filter(|e| e.tab == 0).count(), 6);
        assert_eq!(ENTRIES.iter().filter(|e| e.tab == 1).count(), 16);
        assert_eq!(ENTRIES.iter().filter(|e| e.tab == 2).count(), 7);
        assert!(ENTRIES[..6].iter().all(|e| e.tab == 0) && ENTRIES[6..22].iter().all(|e| e.tab == 1) && ENTRIES[22..].iter().all(|e| e.tab == 2));
        for w in WORDS {
            assert!(ENTRIES.iter().any(|e| e.label == w.1), "{}", w.1);
        }
    }

    #[test]
    fn everyday_words_find_settings() {
        assert_eq!(labels("startup")[0], "Start with Windows");
        assert!(labels("sound").contains(&"Face sounds") && labels("sound").contains(&"Interface sounds"));
        assert_eq!(labels("how do I stop the copied popup?")[0], "“Copied” alerts");
        assert_eq!(labels("shaky")[0], "Bad connection", "a hint's word finds its setting");
        assert!(labels("zzzz").is_empty() && labels("a ?").is_empty());
        assert!(labels("alerts").len() <= 5);
    }

    #[test]
    fn an_answer_names_its_switch() {
        let (text, tags) = read_answer("Turn on **Companion** below. [[setting:companion]]");
        assert_eq!(text, "Turn on Companion below.");
        assert_eq!(tags.len(), 1);
        assert_eq!(ENTRIES[tags[0]].label, "Companion");
        let (text, tags) = read_answer("Not something Pixo has. [[setting:Teleport]] [[setting:");
        assert_eq!(text, "Not something Pixo has. [[setting:");
        assert!(tags.is_empty());
    }

    #[test]
    fn a_switch_writes_its_setting() {
        let mut s = Settings::default();
        for e in &ENTRIES {
            let was = (e.get)(&s);
            (e.set)(&mut s, !was);
            assert_eq!((e.get)(&s), !was, "{}", e.label);
        }
        assert!(help_prompt(&s).contains("- Lock the notch: on · Behaviour"));
    }

    #[test]
    fn the_chips_go_round() {
        let mut s = Settings::default();
        s.animated_visualizer = true;
        s.music_wave = "ribbon".into();
        let mut seen = vec![wave_name(&s)];
        for _ in 0..9 {
            next_wave(&mut s);
            seen.push(wave_name(&s));
        }
        assert_eq!(seen, ["Ribbon", "Pillars", "Bounce", "Pulse", "Mirror", "Silk", "Spikes", "Dots", "Still", "Ribbon"]);
        s.theme = "coffee".into();
        s.neon = false;
        next_theme(&mut s);
        assert_eq!(s.theme, "mono");
        for _ in 0..3 {
            next_theme(&mut s);
        }
        assert!(s.neon && s.theme == "neon");
        next_theme(&mut s);
        assert!(!s.neon && s.theme == "liquid");
    }
}

#[test]
fn reopen_keeps_section() {
    let mut p = SettingsPage::new(pixo_core::no_wake()).sample(2, "", None);
    p.open_section("Calls", &Settings::default());
    p.hidden();
    assert_eq!(p.section, Section::Calls);
}
