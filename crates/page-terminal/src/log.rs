//! Virtualized transcript. Layout only visible rows and retain the user's reading position.
use super::*;
use pixo_kit::theme::{sys, NEON_RED};
use pixo_ui::{mix, rgb, text::byte_pos, Paint};

struct Line {
    text: String,
    error: bool,
    rows: usize,
    units: usize,
}
pub(super) struct Block {
    key: u64,
    command: String,
    pub start: Instant,
    pub done: Option<(i32, bool, f64)>,
    lines: VecDeque<Line>,
    pub lost: usize,
    rows: usize,
    bytes: usize,
}
const HEIGHT: f32 = 15.;
const COLS: usize = 53;
fn split(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    let mut first = true;
    std::iter::from_fn(move || {
        if !first && rest.is_empty() {
            return None;
        }
        first = false;
        let mut cols = 0;
        let cut = rest
            .char_indices()
            .find_map(|(i, c)| {
                cols += if c == '\t' {
                    4
                } else if c as u32 >= 0x2e80 {
                    2
                } else {
                    1
                };
                (cols > COLS).then_some(i)
            })
            .unwrap_or(rest.len());
        let (row, tail) = rest.split_at(cut);
        rest = tail;
        Some(row)
    })
}
fn duration(sec: f64) -> String {
    if sec < 1. {
        format!("{:.0} ms", 1000. * sec)
    } else if sec < 60. {
        format!("{sec:.1} s")
    } else {
        format!("{}:{:02}", sec as usize / 60, sec as usize % 60)
    }
}
impl Block {
    pub fn new(key: u64, cmd: &str) -> Self {
        Self {
            key,
            command: cmd.into(),
            start: Instant::now(),
            done: None,
            lines: VecDeque::new(),
            lost: 0,
            rows: 0,
            bytes: 0,
        }
    }
    pub fn push(&mut self, text: String, error: bool) {
        if self.lines.is_empty() && text.is_empty() {
            return;
        }
        let rows = split(&text).count();
        let units = text.encode_utf16().count();
        self.rows += rows;
        self.bytes += text.len();
        self.lines.push_back(Line {
            text,
            error,
            rows,
            units,
        });
        while self.lines.len() > session::LIMIT || self.bytes > 2 * 1024 * 1024 {
            let old = self.lines.pop_front().unwrap();
            self.rows -= old.rows;
            self.bytes -= old.text.len();
            self.lost += 1;
        }
    }
    pub fn finish(&mut self, code: i32, failed: bool) {
        self.done = Some((code, failed, self.start.elapsed().as_secs_f64()));
        while self.lines.back().is_some_and(|l| l.text.is_empty()) {
            self.lines.pop_back();
            self.rows -= 1;
        }
    }
    fn height(&self) -> f32 {
        34. + HEIGHT * (self.rows + usize::from(self.lost > 0)) as f32
    }
    fn header(&self, ui: &mut Ui, th: &Theme, r: Rect) {
        let (status, color) = if let Some((code, failed, sec)) = self.done {
            let suffix = duration(sec);
            let label = if matches!(code, -1 | 0) {
                suffix
            } else {
                format!("exit {code} · {suffix}")
            };
            (label, if failed { bad(th) } else { th.c(sys::GREEN) })
        } else {
            let sec = self.start.elapsed().as_secs_f64();
            (
                if sec < 1. {
                    t("running")
                } else {
                    duration(sec)
                },
                th.accent,
            )
        };
        let style = mono(th, 10.5).color(th.dim).middle();
        let width = ui.cv.measure(&status, &style, 180.).w;
        let x = r.right() - width - 9.;
        fill_shape(ui, th, r, th.radius(7.), th.ink.a(0.07));
        ui.cv.fill_circle(pt(x - 9., r.cy()), 3., color);
        ui.cv.text(&status, rect(x, r.y, width + 3., r.h), &style);
        ui.cv.text(
            ">",
            rect(r.x + 8., r.y, 12., r.h),
            &mono(th, 12.).color(th.accent).middle(),
        );
        let cmd = rect(r.x + 21., r.y, x - r.x - 39., r.h);
        ui.cv
            .text(&self.command, cmd, &mono(th, 11.5).middle().trim());
        let resp = ui.interact(mix(id("term.header"), self.key), cmd);
        ui.tip(&resp, cmd, &self.command);
    }
    fn copy(&self, range: (usize, usize)) -> String {
        let text = self
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        text[byte_pos(&text, range.0)..byte_pos(&text, range.1)].to_string()
    }
}
fn bad(th: &Theme) -> pixo_ui::Color {
    if th.is_neon() {
        NEON_RED
    } else {
        th.c(rgb(0xFF6B60))
    }
}
pub(super) struct Selection {
    key: u64,
    lost: usize,
    anchor: usize,
    caret: usize,
}
impl Selection {
    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }
}
impl TerminalPage {
    pub(super) fn draw_log(&mut self, ui: &mut Ui, cx: &mut Cx, view: Rect) {
        let th = cx.th;
        let sc = id("term.scroll");
        let content = self.blocks.iter().map(Block::height).sum::<f32>();
        let scroll = ui.st.scroll(sc);
        let force = std::mem::take(&mut self.end);
        let follow = scroll.max() - scroll.target <= 40.;
        let changed = scroll.content != content;
        scroll.content = content;
        scroll.viewport = view.h;
        if force || (changed && follow) {
            scroll.jump(scroll.max());
        }
        ui.scroll_begin(sc, view);
        let top = view.y + ui.st.scroll(sc).y;
        let bottom = top + view.h;
        let mut y = view.y;
        let mut clicked = false;
        let mut stop = false;
        for b in &self.blocks {
            if y >= bottom {
                break;
            }
            if y + b.height() < top {
                y += b.height();
                continue;
            }
            let start = y;
            if y + 23. >= top {
                b.header(ui, th, rect(view.x, y, view.w - 8., 23.));
            }
            y += 26.;
            if b.lost > 0 {
                ui.cv.text(
                    &t("… {0} earlier lines").replace("{0}", &b.lost.to_string()),
                    rect(view.x + 8., y, view.w - 22., HEIGHT),
                    &th.text_dim(10.).middle(),
                );
                y += HEIGHT;
            }
            let area = rect(view.x + 8., y, view.w - 22., HEIGHT * b.rows as f32);
            let key = mix(id("term.selection"), b.key);
            let resp = ui.interact(key, area);
            if resp.hovered || resp.held {
                ui.cursor(Cursor::Text);
            }
            if resp.pressed {
                clicked = true;
                ui.set_focus(key);
                self.selection = Some(Selection {
                    key: b.key,
                    lost: b.lost,
                    anchor: 0,
                    caret: 0,
                });
            }
            let mut selection = self
                .selection
                .as_mut()
                .filter(|s| s.key == b.key && s.lost == b.lost);
            let mut offset = 0;
            for line in &b.lines {
                if y >= bottom {
                    break;
                }
                if y + line.rows as f32 * HEIGHT <= top {
                    y += line.rows as f32 * HEIGHT;
                    offset += line.units + 1;
                    continue;
                }
                let style = mono(th, 11.5)
                    .color(if line.error {
                        bad(th)
                    } else {
                        th.ink.fade(0.88)
                    })
                    .line_height(HEIGHT);
                for row in split(&line.text) {
                    let n = row.encode_utf16().count();
                    if y + HEIGHT > top && y < bottom {
                        let origin = pt(area.x, y);
                        if let Some(layout) = ui.cv.g.layout(row, &style, area.w, HEIGHT) {
                            if let Some(s) = selection.as_deref_mut() {
                                let m = ui.mouse();
                                if (resp.pressed || resp.held) && m.y >= y && m.y < y + HEIGHT {
                                    s.caret = offset
                                        + layout.hit(pt(m.x - origin.x, m.y - origin.y)).min(n);
                                    if resp.pressed {
                                        s.anchor = s.caret;
                                    }
                                }
                                let (a, z) = s.range();
                                if z > offset && a < offset + n {
                                    for mark in
                                        layout.range(a.saturating_sub(offset), (z - offset).min(n))
                                    {
                                        ui.cv.fill_rect(
                                            mark.offset(origin.x, origin.y),
                                            th.accent.a(0.35),
                                        );
                                    }
                                }
                            }
                            let visible = ((y + HEIGHT).min(bottom) - y.max(top)) / HEIGHT;
                            let alpha = ((visible - 0.4) / 0.6).clamp(0., 1.);
                            ui.cv.draw_layout(&layout, origin, style.color.fade(alpha));
                        }
                    }
                    offset += n;
                    y += HEIGHT;
                }
                offset += 1;
            }
            if let Some(s) = selection {
                if resp.double_clicked || ui.take_key(65, true, false) {
                    s.anchor = 0;
                    s.caret = b
                        .lines
                        .iter()
                        .map(|l| l.units + 1)
                        .sum::<usize>()
                        .saturating_sub(1);
                    ui.animate();
                }
                if ui.take_key(67, true, false) || resp.right_clicked {
                    if s.caret != s.anchor {
                        pixo_ui::win::set_clipboard_text(&b.copy(s.range()));
                    } else if !resp.right_clicked {
                        stop = true;
                    }
                }
            }
            y = start + b.height();
        }
        ui.scroll_end(sc, view, content, &Paint::from(th.dim.a(0.45)));
        if clicked {
            self.typing(cx, true);
        }
        if stop {
            self.stop();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_and_copy() {
        let mut b = Block::new(1, "echo");
        b.push("".into(), false);
        b.push("🚀abc".into(), false);
        b.push("β".into(), true);
        assert_eq!(b.copy((2, 7)), "abc\nβ");
        for i in 0..1500 {
            b.push(i.to_string(), false);
        }
        assert_eq!((b.lost, b.lines.len()), (2, 1500));
    }
    #[test]
    fn wrap_and_time() {
        assert_eq!(split("").count(), 1);
        assert_eq!(split(&"z".repeat(COLS * 2)).count(), 2);
        assert_eq!(duration(90.1), "1:30");
    }
}
