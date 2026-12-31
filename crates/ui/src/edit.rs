//! A text box: caret, selection, clipboard, undo, word moves, one line or many. Text is shaped by
//! DirectWrite, so any script, emoji and right-to-left text edit correctly.

use crate::color::Color;
use crate::geom::{pt, rect, Rect};
use crate::text::{byte_pos, utf16_pos, TextStyle};
use crate::ui::{vk, Cursor, Id, Ui};
use crate::win::{clipboard_text, set_clipboard_text};

#[derive(Clone, Debug, Default)]
pub struct EditState {
    pub(crate) last_used: u64,
    /// Byte offsets into the text.
    pub caret: usize,
    pub anchor: usize,
    scroll: f32,
    vertical: crate::ui::Scroll,
    last_caret: Option<usize>,
    history: History,
    blink_from: f64,
    selecting: bool,
    /// The last edit was typing (so a run of letters undoes as one step).
    typing_run: bool,
}

/// A history entry replaces only the changed span. Keeping 100 copies of a
/// long note for 100 backspaces used to dwarf the note itself.
#[derive(Clone, Debug)]
struct Change {
    start: usize,
    end: usize,
    replacement: Box<str>,
    caret: usize,
}

impl Change {
    fn inverse(before: &str, after: &str, caret: usize) -> Self {
        let mut start = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
        while !before.is_char_boundary(start) { start -= 1; }
        let mut common = before[start..].bytes().rev().zip(after[start..].bytes().rev())
            .take_while(|(a, b)| a == b).count();
        while !before.is_char_boundary(before.len() - common) { common -= 1; }
        Self { start, end: after.len() - common, replacement: before[start..before.len() - common].into(), caret }
    }
}

#[derive(Clone, Debug, Default)]
struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
    // Pages can replace the string behind a persistent widget ID.
    expected: Option<u64>,
}

impl History {
    fn stamp(text: &str) -> u64 {
        use std::hash::{DefaultHasher, Hasher};
        let mut h = DefaultHasher::new();
        h.write(text.as_bytes());
        h.finish()
    }

    fn sync(&mut self, text: &str) -> bool {
        if self.expected.is_some_and(|key| key != Self::stamp(text)) {
            *self = Self::default();
            return false;
        }
        true
    }

    fn record(&mut self, before: &str, after: &str, caret: usize) {
        self.undo.push(Change::inverse(before, after, caret));
        if self.undo.len() > 100 { self.undo.remove(0); }
        self.redo.clear();
        self.expected = Some(Self::stamp(after));
    }

    fn step(&mut self, text: &mut String, caret: usize, redo: bool) -> Option<usize> {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Change { start, end, replacement, caret: next } = from.pop()?;
        let old = text.get(start..end)?;
        to.push(Change { start, end: start + replacement.len(), replacement: old.into(), caret });
        text.replace_range(start..end, &replacement);
        self.expected = Some(Self::stamp(text));
        Some(next)
    }
}

fn copy_selection(text: &str, st: &EditState, cut: bool, write: impl FnOnce(&str) -> bool) -> bool {
    let (a, b) = st.selection();
    a != b && write(&text[a..b]) && cut
}

impl EditState {
    pub fn select_all(&mut self, text: &str) {
        self.last_caret = None;
        self.typing_run = false;
        self.anchor = 0;
        self.caret = text.len();
    }
    pub fn to_end(&mut self, text: &str) {
        self.last_caret = None;
        self.typing_run = false;
        self.caret = text.len();
        self.anchor = self.caret;
    }
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }
    fn clamp(&mut self, text: &str) {
        let fix = |i: usize| {
            let mut i = i.min(text.len());
            while i > 0 && !text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        self.caret = fix(self.caret);
        self.anchor = fix(self.anchor);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EditStyle<'a> {
    pub text: TextStyle,
    pub placeholder: &'a str,
    pub placeholder_color: Color,
    pub selection: Color,
    pub caret: Color,
    pub multiline: bool,
    /// Many lines: Enter sends (Shift+Enter makes a new line). Off: Enter makes a new line.
    pub enter_submits: bool,
    /// Optional list-aware line break. Runs inside the same undo step as ordinary Enter.
    pub continue_line: Option<fn(&str, usize) -> Option<(String, usize)>>,
    /// Shown as dots.
    pub secret: bool,
    /// Longest text accepted, in characters (0: no limit).
    pub max_chars: usize,
}

impl<'a> EditStyle<'a> {
    pub fn new(text: TextStyle) -> EditStyle<'a> {
        EditStyle { text, placeholder: "", placeholder_color: text.color.fade(0.45), selection: Color::rgba(0.04, 0.52, 1.0, 0.45), caret: text.color, multiline: false, enter_submits: true, continue_line: None, secret: false, max_chars: 0 }
    }
    pub fn placeholder(mut self, p: &'a str) -> Self {
        self.placeholder = p;
        self
    }
    pub fn multiline(mut self, enter_submits: bool) -> Self {
        self.multiline = true;
        self.enter_submits = enter_submits;
        self.text.wrap = true;
        self
    }
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EditResult {
    pub changed: bool,
    /// Enter (or Ctrl+Enter in a many-line box where Enter makes a new line).
    pub submitted: bool,
    pub focused: bool,
    pub gained_focus: bool,
    /// Characters typed this frame (for the typing sound).
    pub typed: u32,
    /// Right-clicked: the app shows its Cut / Copy / Paste menu.
    pub menu: bool,
    /// How tall the text is (a many-line box that grows with its content).
    pub content_h: f32,
}

impl EditResult {
    /// The notch starts without OS focus. The first press must request the keyboard
    /// even though text input stays disabled until Windows grants focus.
    pub fn wants_keyboard(&self) -> bool {
        self.focused || self.gained_focus
    }
}

fn display_text(text: &str, secret: bool) -> std::borrow::Cow<'_, str> {
    if secret {
        "\u{25CF}".repeat(text.chars().count()).into()
    } else {
        text.into()
    }
}

/// A secret is shown as dots of 3 bytes each: positions map by character count.
fn to_disp(text: &str, secret: bool, i: usize) -> usize {
    if secret {
        text[..i.min(text.len())].chars().count() * 3
    } else {
        i
    }
}

fn from_disp(text: &str, secret: bool, i: usize) -> usize {
    if secret {
        text.char_indices().nth(i / 3).map(|(p, _)| p).unwrap_or(text.len())
    } else {
        i
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn prev_char(text: &str, i: usize) -> usize {
    text[..i].char_indices().next_back().map(|(p, _)| p).unwrap_or(0)
}

fn next_char(text: &str, i: usize) -> usize {
    text[i..].chars().next().map(|c| i + c.len_utf8()).unwrap_or(text.len())
}

fn prev_word(text: &str, i: usize) -> usize {
    let mut it = text[..i].char_indices().rev().peekable();
    let mut at = i;
    while let Some(&(p, c)) = it.peek() {
        if is_word(c) {
            break;
        }
        at = p;
        it.next();
    }
    while let Some(&(p, c)) = it.peek() {
        if !is_word(c) {
            break;
        }
        at = p;
        it.next();
    }
    at
}

fn next_word(text: &str, i: usize) -> usize {
    let mut it = text[i..].char_indices().peekable();
    let mut at = i;
    while let Some(&(p, c)) = it.peek() {
        if !is_word(c) {
            break;
        }
        at = i + p + c.len_utf8();
        it.next();
    }
    while let Some(&(p, c)) = it.peek() {
        if is_word(c) {
            break;
        }
        at = i + p + c.len_utf8();
        it.next();
    }
    at
}

fn word_at(text: &str, i: usize) -> (usize, usize) {
    let mut a = i.min(text.len());
    let mut b = a;
    while a > 0 {
        let p = prev_char(text, a);
        if !text[p..].chars().next().is_some_and(is_word) {
            break;
        }
        a = p;
    }
    while b < text.len() {
        if !text[b..].chars().next().is_some_and(is_word) {
            break;
        }
        b = next_char(text, b);
    }
    if a == b && b < text.len() {
        b = next_char(text, b);
    }
    (a, b)
}

impl Ui<'_, '_> {
    pub fn edit_state(&mut self, id: Id) -> &mut EditState {
        let state = self.st.edits.entry(id).or_default();
        state.last_used = self.st.frame;
        state
    }

    /// A text box in `r`. The app draws the box's chrome; this draws the text, selection and caret.
    pub fn edit(&mut self, id: Id, r: Rect, text: &mut String, style: &EditStyle) -> EditResult {
        self.edit_in(id, r, r, text, style)
    }

    /// Include the visible padding in hit testing without moving the caret
    /// origin or changing the available space for rendering text.
    pub fn edit_in(&mut self, id: Id, hit: Rect, r: Rect, text: &mut String, style: &EditStyle) -> EditResult {
        let mut out = EditResult::default();
        let resp = self.drag_interact(id, hit);
        if resp.hovered || resp.held {
            self.cursor(Cursor::Text);
        }
        let had_focus = self.has_focus(id);
        if resp.pressed {
            self.set_focus(id);
            out.gained_focus = !had_focus;
        }
        if resp.right_clicked {
            self.set_focus(id);
            out.gained_focus = !had_focus;
            out.menu = true;
        }
        let focused = self.st.focus == id;
        out.focused = focused && self.input.focused;
        if focused {
            self.st.visible_editor = id;
            if resp.pressed || resp.right_clicked || (out.focused && (!self.input.text.is_empty() || !self.input.keys.is_empty())) {
                self.st.engaged_editor = id;
            }
        }

        let secret = style.secret;
        let max_w = if style.multiline { r.w } else { f32::INFINITY };
        let line_h = if style.multiline { 0. } else { self.cv.g.line_height(&style.text) };
        let time = self.st.time;
        let mut st = std::mem::take(self.edit_state(id));
        if secret {
            // A persistent editor ID may be reused after leaving the provider card.
            st.history = Default::default();
        }
        st.clamp(text);

        // Only pointer hit testing needs a layout before editing. Ordinary
        // redraws and keyboard input shape the final value just once.
        if resp.double_clicked || resp.pressed || (resp.held && st.selecting) {
            let shown = display_text(text, secret);
            let display = shown.as_ref();
            let mouse = self.mouse();
            let origin = if style.multiline { pt(r.x, r.y - st.vertical.y) } else { pt(r.x - st.scroll, r.y + (r.h - line_h) / 2.0) };
            st.typing_run = false;
            if let Some(l) = self.cv.g.layout(if display.is_empty() { " " } else { display }, &style.text, max_w, f32::INFINITY) {
                let hit = |p| from_disp(text, secret, byte_pos(display, l.hit(pt(p - origin.x, mouse.y - origin.y)))).min(text.len());
                if resp.double_clicked {
                    let (a, b) = word_at(text, hit(mouse.x));
                    st.anchor = a;
                    st.caret = b;
                    st.selecting = false;
                } else if resp.pressed {
                    st.caret = hit(mouse.x);
                    if !self.input.shift {
                        st.anchor = st.caret;
                    }
                    st.selecting = true;
                    st.blink_from = time;
                } else if resp.held && st.selecting {
                    st.caret = hit(mouse.x);
                }
            }
        }
        if resp.released {
            st.selecting = false;
        }

        // ── keyboard
        if out.focused && (!self.input.keys.is_empty() || !self.input.text.is_empty()) {
            // Pointer motion, blinking and navigation must not copy a whole note.
            let mut before: Option<String> = None;
            if !st.history.sync(text) { st.typing_run = false; }
            let mut before_caret = st.caret;
            let mut edited = false;
            let mut typed_now = false;

            let delete_selection = |st: &mut EditState, text: &mut String| -> bool {
                let (a, b) = st.selection();
                if a == b {
                    return false;
                }
                text.replace_range(a..b, "");
                st.caret = a;
                st.anchor = a;
                true
            };
            let insert = |st: &mut EditState, text: &mut String, s: &str| {
                delete_selection(st, text);
                // Most keystrokes need no normalization or extra allocation.
                let normalized;
                let mut s = if s.contains(['\r', '\n']) {
                    normalized = if style.multiline {
                        s.replace("\r\n", "\n").replace('\r', "\n")
                    } else {
                        s.replace(['\r', '\n'], " ")
                    };
                    normalized.as_str()
                } else { s };
                if style.max_chars > 0 {
                    let room = style.max_chars.saturating_sub(text.chars().count());
                    if let Some((end, _)) = s.char_indices().nth(room) { s = &s[..end]; }
                }
                text.insert_str(st.caret, s);
                st.caret += s.len();
                st.anchor = st.caret;
            };

            let keys = std::mem::take(&mut self.input.keys);
            let mut left_over = Vec::new();
            for k in keys {
                let line_break = style.multiline && (k.shift || (!style.enter_submits && !k.ctrl));
                if matches!((k.vk, k.ctrl), (vk::X | vk::V, true) | (vk::BACK | vk::DELETE, _))
                    || (k.vk == vk::ENTER && line_break) {
                    before.get_or_insert_with(|| text.clone());
                }
                let extend = k.shift;
                let mut moved = true;
                match (k.vk, k.ctrl) {
                    (vk::LEFT, false) if !k.alt => st.caret = if st.has_selection() && !extend { st.selection().0 } else { prev_char(text, st.caret) },
                    (vk::RIGHT, false) if !k.alt => st.caret = if st.has_selection() && !extend { st.selection().1 } else { next_char(text, st.caret) },
                    (vk::LEFT, true) => st.caret = prev_word(text, st.caret),
                    (vk::RIGHT, true) => st.caret = next_word(text, st.caret),
                    (vk::HOME, ctrl) => st.caret = if ctrl || !style.multiline { 0 } else { text[..st.caret].rfind('\n').map(|p| p + 1).unwrap_or(0) },
                    (vk::END, ctrl) => st.caret = if ctrl || !style.multiline { text.len() } else { text[st.caret..].find('\n').map(|p| st.caret + p).unwrap_or(text.len()) },
                    (vk::UP, false) | (vk::DOWN, false) if style.multiline && !k.alt => {
                        // Earlier keys in this frame may have changed byte boundaries.
                        // Both caret lookup and hit testing must use the current text.
                        let shown = display_text(text, secret);
                        let display = shown.as_ref();
                        let Some(l) = self.cv.g.layout(if display.is_empty() { " " } else { display }, &style.text, max_w, f32::INFINITY) else {
                            left_over.push(k);
                            continue;
                        };
                        let c = l.caret(utf16_pos(display, to_disp(text, secret, st.caret)));
                        let y = c.y + c.h / 2.0 + if k.vk == vk::UP { -c.h } else { c.h };
                        if y < 0.0 || y > l.size.h {
                            // off the first or last line: let the app have the key (history, a list)
                            left_over.push(k);
                            continue;
                        }
                        st.caret = from_disp(text, secret, byte_pos(display, l.hit(pt(c.x, y)))).min(text.len());
                    }
                    (vk::A, true) => {
                        st.select_all(text);
                        continue;
                    }
                    (vk::C, true) | (vk::X, true) => {
                        if !secret && copy_selection(text, &st, k.vk == vk::X, set_clipboard_text) {
                            edited |= delete_selection(&mut st, text);
                        }
                        continue;
                    }
                    (vk::V, true) => {
                        if let Some(clip) = clipboard_text() {
                            insert(&mut st, text, &clip);
                            edited = true;
                        }
                        continue;
                    }
                    (vk::Z | vk::Y, true) => {
                        // Several key events can arrive between two frames.
                        if let Some(saved) = before.take().filter(|v| !secret && edited && v != text) {
                            st.history.record(&saved, text, before_caret);
                        }
                        edited = false;
                        if let Some(c) = st.history.step(text, st.caret, k.vk == vk::Y) {
                            st.caret = c;
                            st.anchor = c;
                            st.clamp(text);
                            out.changed = true;
                        }
                        before_caret = st.caret;
                        st.typing_run = false;
                        continue;
                    }
                    (vk::BACK, ctrl) => {
                        if !delete_selection(&mut st, text) && st.caret > 0 {
                            let a = if ctrl { prev_word(text, st.caret) } else { prev_char(text, st.caret) };
                            text.replace_range(a..st.caret, "");
                            st.caret = a;
                        }
                        st.anchor = st.caret;
                        edited = true;
                        continue;
                    }
                    (vk::DELETE, ctrl) => {
                        if !delete_selection(&mut st, text) && st.caret < text.len() {
                            let b = if ctrl { next_word(text, st.caret) } else { next_char(text, st.caret) };
                            text.replace_range(st.caret..b, "");
                        }
                        st.anchor = st.caret;
                        edited = true;
                        continue;
                    }
                    (vk::ENTER, _) => {
                        if line_break {
                            let continued = if !k.shift && !st.has_selection() {
                                style.continue_line.and_then(|f| f(text, st.caret))
                            } else { None };
                            if let Some((updated, at)) = continued {
                                *text = updated;
                                st.anchor = at;
                                st.caret = at;
                            } else {
                                insert(&mut st, text, "\n");
                            }
                            self.st.edit_cue = Some("enter");
                            edited = true;
                        } else {
                            self.st.edit_cue = Some("enter");
                            out.submitted = true;
                        }
                        continue;
                    }
                    _ => {
                        left_over.push(k);
                        moved = false;
                    }
                }
                if moved {
                    if !extend {
                        st.anchor = st.caret;
                    }
                    st.blink_from = time;
                    st.typing_run = false;
                }
            }
            self.input.keys = left_over;

            if !self.input.text.is_empty() && !self.input.ctrl {
                let typed: String = self.input.text.chars().filter(|c| !c.is_control()).collect();
                if !typed.is_empty() {
                    self.st.edit_cue = Some(if typed.ends_with(' ') { "space" } else { "letter" });
                    out.typed = typed.chars().count() as u32;
                    let append = before.is_none() && st.typing_run && !st.has_selection()
                        && st.history.undo.last().is_some_and(|change| change.end == st.caret);
                    if !append { before.get_or_insert_with(|| text.clone()); }
                    let previous = st.caret;
                    insert(&mut st, text, &typed);
                    if append && st.caret != previous {
                        if let Some(change) = st.history.undo.last_mut() { change.end = st.caret; }
                        st.history.expected = Some(History::stamp(text));
                        st.blink_from = time;
                        out.changed = true;
                    }
                    edited = true;
                    typed_now = true;
                }
                self.input.text.clear();
            }

            if let Some(before) = before.filter(|value| edited && text != value) {
                if !typed_now && !self.input.ctrl && text.len() < before.len() { self.st.edit_cue = Some("back"); }
                if !secret { st.history.record(&before, text, before_caret); }
                st.typing_run = typed_now;
                st.blink_from = time;
                out.changed = true;
            }
        } else {
            st.selecting &= resp.held;
        }
        st.clamp(text);

        // ── draw (with the text as it is now)
        let shown = display_text(text, secret);
        let display = shown.as_ref();
        let layout = self.cv.g.layout(if display.is_empty() { " " } else { display }, &style.text, max_w, f32::INFINITY);
        if let Some(l) = &layout {
            out.content_h = l.size.h;
            let caret_box = if out.focused {
                l.caret(utf16_pos(display, to_disp(text, secret, st.caret)))
            } else {
                Rect::default()
            };
            if style.multiline {
                let sc = &mut st.vertical;
                sc.content = l.size.h;
                sc.viewport = r.h;
                // Reveal on input, not on every paint. Users can read earlier
                // lines without losing either their scroll position or caret.
                if out.focused && (out.changed || resp.pressed || st.last_caret != Some(st.caret)) {
                    let y = sc.y.min(caret_box.y).max(caret_box.bottom() - r.h);
                    sc.jump(y);
                }
                st.last_caret = out.focused.then_some(st.caret);
                let wheel = self.wheel_over(r);
                if !sc.advance(wheel * (40. / 48.), self.st.dt, self.st.reduce_motion) {
                    self.animate();
                }
                st.scroll = sc.y;
            } else {
                let max = (l.size.w + 2.0 - r.w).max(0.0);
                if out.focused {
                    if caret_box.x < st.scroll {
                        st.scroll = (caret_box.x - r.w * 0.25).max(0.0);
                    } else if caret_box.x > st.scroll + r.w - 2.0 {
                        st.scroll = caret_box.x - r.w + 2.0;
                    }
                }
                st.scroll = st.scroll.clamp(0.0, max);
            }
            let origin = if style.multiline { pt(r.x, r.y - st.scroll) } else { pt(r.x - st.scroll, r.y + (r.h - line_h) / 2.0) };
            self.cv.push_clip(rect(r.x - 1.0, r.y, r.w + 2.0, r.h));
            if text.is_empty() {
                if !style.placeholder.is_empty() {
                    let mut ps = style.text.color(style.placeholder_color).trim();
                    ps.valign = if style.multiline { 0.0 } else { 0.5 };
                    self.cv.text(style.placeholder, r, &ps);
                }
            } else {
                let (a, b) = st.selection();
                if a != b && focused {
                    for sel in l.range(utf16_pos(display, to_disp(text, secret, a)), utf16_pos(display, to_disp(text, secret, b))) {
                        self.cv.fill_rrect(sel.offset(origin.x, origin.y), 2.0, style.selection);
                    }
                }
                self.cv.draw_layout(l, origin, style.text.color);
            }
            if out.focused {
                // blink: half a second on, half off, solid right after a key
                let phase = (time - st.blink_from) % 1.06;
                if phase < 0.53 {
                    let x = (origin.x + caret_box.x).round();
                    self.cv.fill_rect(rect(x, origin.y + caret_box.y + 1.0, 1.2, caret_box.h - 2.0), style.caret);
                }
                self.wake_in(0.53 - phase % 0.53 + 0.005);
            }
            self.cv.pop();
        }

        *self.st.edits.entry(id).or_default() = st;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_clipboard_write_cannot_cut_the_selection() {
        let mut st = EditState::default();
        st.select_all("你好");
        assert!(!copy_selection("你好", &st, true, |_| false));
        assert!(!copy_selection("你好", &st, false, |_| true));
        assert!(copy_selection("你好", &st, true, |s| s == "你好"));
    }

    #[test]
    fn history_preserves_unicode_and_rejects_a_reused_editor() {
        for (before, after) in [("fête","fête🚲"), ("aé☀", "aè☀"), ("🚲", "🌲"), ("", "新"), ("aaab", "ab")] {
            let mut h = History::default();
            let mut text = after.to_string();
            h.record(before, after, before.len());
            assert_eq!(h.step(&mut text, after.len(), false), Some(before.len()));
            assert_eq!(text, before);
            assert_eq!(h.step(&mut text, before.len(), true), Some(after.len()));
            assert_eq!(text, after);
            assert!(!h.sync("different document"));
            assert!(h.step(&mut text, 0, false).is_none());
        }
    }

    #[test]
    fn backspace_history_keeps_only_the_deleted_bytes() {
        let mut h = History::default();
        let mut text = "x".repeat(100_000);
        for _ in 0..110 {
            h.record(&text, &text[..text.len()-1], text.len());
            text.pop();
        }
        assert_eq!(h.undo.len(), 100);
        assert_eq!(h.undo.iter().map(|c| c.replacement.len()).sum::<usize>(),100);
    }

    #[test]
    fn typing_across_frames_undoes_as_one_step() {
        use crate::{Gfx, Input, KeyPress, UiState};
        crate::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(200, 80, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input { focused: true, ..Input::default() };
        let style = EditStyle::new(TextStyle::new(12., crate::white(1.)));
        let mut text = String::from("abc");
        for (frame, expected) in ["abcé", "abcé世", "abcé世🎵", "abc", "abcé世🎵"].iter().enumerate() {
            if frame < 3 {
                input.text = ["é", "世", "🎵"][frame].into();
            } else {
                input.keys.push(KeyPress { vk: if frame == 3 { vk::Z } else { vk::Y },
                    ctrl: true, shift: false, alt: false, repeat: false });
            }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            if frame == 0 {
                ui.set_focus(1);
                ui.edit_state(1).to_end(&text);
            }
            assert!(ui.edit(1, rect(0., 0., 190., 70.), &mut text, &style).changed);
            assert_eq!(text, *expected);
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
    }

    #[test]
    fn reading_a_focused_note_keeps_scroll_until_editing_resumes() {
        use crate::{Gfx, Input, KeyPress, UiState};
        crate::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(200, 80, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input { mouse_in: true, focused: true, mouse: pt(30., 30.), ..Input::default() };
        let style = EditStyle::new(TextStyle::new(12., crate::white(1.))).multiline(false);
        let mut text = "A long note\n".repeat(20);
        let original = text.clone();
        let mut previous = 0.;
        let mut bottom = 0.;
        for i in 0..39 {
            if i == 1 { input.wheel = 2.; }
            if i == 36 { input.text.push('é'); }
            if i == 37 || i == 38 {
                input.keys.push(KeyPress { vk: if i == 37 { vk::Z } else { vk::Y }, ctrl: true, shift: false, alt: false, repeat: false });
            }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, i as f64 / 60.);
            if i == 0 {
                ui.set_focus(1);
                ui.edit_state(1).to_end(&text);
            }
            let result = ui.edit(1, rect(0., 0., 190., 70.), &mut text, &style);
            let y = ui.edit_state(1).scroll;
            match i {
                0 => { bottom = y; assert!(bottom > 100.); }
                1..=35 => {
                    assert!(y <= previous && !result.changed);
                    if i == 35 { assert!(bottom - y > 75.); }
                }
                36 => assert!(result.changed && y >= bottom - 1. && text.ends_with('é')),
                37 => assert_eq!(text, original),
                _ => assert!(text.ends_with('é')),
            }
            previous = y;
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
    }

    #[test]
    fn crash_guard_vertical_navigation_after_unicode_edit() {
        // Enter at byte 0, then Down before repaint. Byte 1 would split the
        // original first character if we reused the old display string.
        let mut text = String::from("é😀");
        text.insert(0, '\n');
        for secret in [false, true] {
            let display = display_text(&text, secret);
            let pos = utf16_pos(&display, to_disp(&text, secret, 1));
            assert_eq!(pos, 1);
            let hit = from_disp(&text, secret, byte_pos(&display, pos + 1));
            assert_eq!(hit, 3);
            assert_eq!(&text[hit..], "😀");
        }
    }

    #[test]
    fn word_moves() {
        let t = "hello, big world";
        assert_eq!(next_word(t, 0), 7);
        assert_eq!(next_word(t, 7), 11);
        assert_eq!(prev_word(t, 16), 11);
        assert_eq!(prev_word(t, 11), 7);
        assert_eq!(prev_word(t, 3), 0);
        assert_eq!(word_at(t, 8), (7, 10));
    }

    #[test]
    fn char_moves_respect_utf8() {
        let t = "aé😀";
        assert_eq!(next_char(t, 1), 3);
        assert_eq!(next_char(t, 3), 7);
        assert_eq!(prev_char(t, 7), 3);
        assert_eq!(prev_char(t, 0), 0);
        assert_eq!(next_char(t, 7), 7);
    }

    #[test]
    fn state_never_lands_inside_a_character() {
        let mut s = EditState { caret: 2, anchor: 99, ..Default::default() };
        s.clamp("aé");
        assert_eq!((s.caret, s.anchor), (1, 3));
    }
}
