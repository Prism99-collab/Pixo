use super::*;
use pixo_tools::clipboard::{age, is_link, nice_text, Age};
use pixo_ui::{mix, Cursor, Paint, TextStyle};
use std::{os::windows::process::CommandExt, process::Command};
const HEIGHT: f32 = 36.;
pub fn open(path: &str, reveal: bool) {
    let mut command = Command::new("explorer.exe");
    if reveal {
        command.arg("/select,");
    }
    command.arg(path).creation_flags(0x08000000);
    let _ = command.spawn();
}
fn size(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{} KB", n / 1024),
        1048576..=1073741823 => format!("{:.1} MB", n as f64 / 1048576.),
        _ => format!("{:.1} GB", n as f64 / 1073741824.),
    }
}
fn ago(at: i64) -> String {
    match age(at, pixo_core::time::now_unix()) {
        Age::Now => t("now"),
        Age::Minutes(m) => format!("{m} min"),
        Age::Hours(h) => format!("{h} h"),
        Age::Yesterday => t("Yesterday"),
        Age::Date(at) => {
            let d = pixo_core::time::local_from_unix(at);
            format!("{:02}/{:02}", d.day, d.month)
        }
    }
}
struct Row {
    key: u64,
    title: String,
    detail: String,
    glyph: &'static str,
    text: Option<String>,
    path: Option<String>,
    pin: bool,
    clip: Option<u64>,
}
impl Row {
    fn clip(c: &Clip) -> Self {
        let link = c.text.as_deref().is_some_and(is_link);
        let title = c
            .text
            .as_deref()
            .map(|s| nice_text(&s.chars().take(320).collect::<String>()))
            .unwrap_or_else(|| t("Picture"));
        let mut hint = if !c.collection.is_empty(){ c.collection.clone() } else if c.pinned { t("Pinned") } else { ago(c.at) };
        if c.favorite {hint.insert_str(0,"★ ");}
        Self {
            key: mix(id("hist"), c.id),
            title,
            detail: if link {
                format!("LINK  ·  {hint}")
            } else {
                hint
            },
            glyph: if c.image.is_some() {
                "\u{EB9F}"
            } else if link {
                "\u{E71B}"
            } else {
                "\u{E8D2}"
            },
            text: c.text.clone(),
            path: c.image.as_ref().map(|p| p.to_string_lossy().into_owned()),
            pin: c.pinned,
            clip: Some(c.id),
        }
    }
    fn shelf(e: &ShelfEntry) -> Self {
        let detail = if e.item.text.is_some() {
            t("Text")
        } else if let Some(n) = e.size {
            size(n)
        } else if e.known {
            t("Folder")
        } else {
            "…".into()
        };
        Self {
            key: mix(id("shelf"), id(e.item.path.as_ref().unwrap_or(&e.name))),
            title: e.name.clone(),
            detail,
            glyph: if e.item.text.is_some() {
                "\u{E8D2}"
            } else {
                "\u{E8A5}"
            },
            text: e.item.text.clone(),
            path: e.item.path.clone(),
            pin: false,
            clip: None,
        }
    }
    fn recent(f: &RecentFile) -> Self {
        Self {
            key: mix(id("recent"), id(&f.path)),
            title: f.name.clone(),
            detail: format!("{}  ·  {}", size(f.size), ago(f.modified)),
            glyph: "\u{E8A5}",
            text: None,
            path: Some(f.path.clone()),
            pin: false,
            clip: None,
        }
    }
}
fn matches(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}
impl ClipboardPage {
    pub(super) fn list(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, list: List) {
        let key = id(match list {
            List::History => "clips.history",
            List::Shelf => "clips.shelf",
            List::Recent => "clips.recent",
        });
        let query = self.query.trim().to_lowercase();
        let th = cx.th;
        ui.scroll_begin(key, r);
        let sc = ui.st.scroll(key);
        let top = sc.y.max(0.);
        let pics: Vec<_> = if list == List::History {
            self.library.search(&self.clips,&query);
            self.clips
                .clips
                .iter()
                .enumerate().filter(|(i,c)| c.image.is_some() && self.library.includes(c) && self.library.matches(*i)).map(|(_,c)|c)
                .take(9)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let grid_h = pics.len().div_ceil(3) as f32 * 66.;
        let mut count = 0;
        let mut visible = Vec::with_capacity(7);
        let mut offer = |yes: bool, make: &dyn Fn() -> Row| {
            if yes {
                let y = grid_h + count as f32 * HEIGHT;
                if y + HEIGHT > top && y < top + r.h {
                    visible.push((y, make()));
                }
                count += 1;
            }
        };
        match list {
            List::History => {
                for (i,c) in self.clips.clips.iter().enumerate() {
                    if c.image.is_some() && pics.iter().any(|p| p.id == c.id) {
                        continue;
                    }
                    offer(
                        self.library.includes(c) && self.library.matches(i),
                        &|| Row::clip(c),
                    );
                }
            }
            List::Shelf => {
                for s in &self.shelf {
                    offer(matches(&s.name, &query), &|| Row::shelf(s));
                }
            }
            List::Recent => {
                for f in &self.recent {
                    offer(matches(&f.name, &query), &|| Row::recent(f));
                }
            }
        }
        if count == 0 && pics.is_empty() {
            let (glyph, title, hint) = match list {
                _ if !query.is_empty() => ("\u{E721}", "No results", "Try another search"),
                List::History if self.clips.unreadable => {
                    ("\u{E7BA}", "History unavailable", "Saved items left intact")
                }
                List::History if !cx.settings.clip_history_on => {
                    ("\u{E72E}", "History is off", "Enable it in Settings")
                }
                List::History if self.library.filtered() => ("\u{E8B7}", "No saved clips here", "Open Collections to see all clips"),
                List::History => ("\u{E8C8}", "Nothing copied yet", "Copy text or a picture"),
                List::Shelf => (
                    "\u{E896}",
                    "Your shelf is empty",
                    "Drop files or text on the notch",
                ),
                List::Recent if self.reading.is_some() => ("\u{E823}", "Loading…", ""),
                List::Recent => (
                    "\u{E8B7}",
                    "No new files",
                    "Downloads, screenshots and desktop",
                ),
            };
            // One companion per page. Keep the second column's file icon.
            if list == List::History && !self.clips.unreadable {
                pixo_kit::companion::illustration(ui, cx, rect(r.cx() - 29., r.cy() - 43., 58., 30.), glyph);
            } else {
                ui.cv.text(
                    glyph,
                    rect(r.x, r.cy() - 43., r.w, 28.),
                    &TextStyle::icon(21., th.accent),
                );
            }
            ui.cv.text(
                &t(title),
                rect(r.x, r.cy() - 7., r.w, 21.),
                &th.title(12.).center().middle().trim(),
            );
            let help = rect(r.x + 4., r.cy() + 15., r.w - 8., 27.);
            if list == List::History && query.is_empty() && !self.clips.unreadable && !cx.settings.clip_history_on {
                if pixo_kit::capsule(ui, th, id("clips.enable"), help, &t(hint), pixo_kit::Tone::Selected).clicked {
                    cx.cmds.push(Cmd::OpenPrefs("Behaviour".into()));
                }
            } else {
                ui.cv.text(&t(hint), help,
                    &th.text_dim(10.5).center().wrap().line_height(13.).max_lines(2).trim());
            }
        }
        let content_h = grid_h + count as f32 * HEIGHT;
        let width = r.w - if content_h > r.h { 8. } else { 0. };
        for (i, c) in pics.iter().enumerate() {
            let y = (i / 3) as f32 * 66.;
            if y + 66. > top && y < top + r.h {
                let a = rect(r.x, r.y + y, width, 62.).col(i % 3, 3, 4.);
                self.row(ui, cx, a, list, Row::clip(c));
            }
        }
        for (y, item) in visible {
            self.row(ui, cx, rect(r.x, r.y + y, width, HEIGHT - 1.), list, item);
        }
        ui.scroll_end(key, r, content_h, &Paint::from(th.dim.a(0.45)));
        ui.wake_in(60.);
    }
    fn row(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, list: List, item: Row) {
        let th = cx.th;
        let key = item.key;
        let grid = r.h > HEIGHT;
        let actions=if list==List::History {3}else{2};
        let content = if grid {
            rect(r.x, r.y, r.w, r.h - 20.)
        } else {
            rect(r.x, r.y, r.w - 23.*actions as f32, r.h)
        };
        let hit = ui.interact(key, content);
        if hit.hovered {
            ui.cursor(Cursor::Hand);
        }
        let hover = ui.feedback(mix(key, 49), &hit, 0.78);
        let copied = self
            .copied
            .is_some_and(|(k, at)| k == key && ui.st.time < at);
        let confirmation = ui.feedback(mix(key, 50), &pixo_ui::Response {
            hovered: copied, ..Default::default()
        }, 1.);
        if confirmation > 0.001 || hover > 0.001 || item.pin {
            pixo_kit::fill_shape(
                ui,
                th,
                r,
                th.radius(8.),
                th.accent.a((0.17 * confirmation).max(hover * 0.09 + if item.pin { 0.055 } else { 0. })),
            );
        }
        if grid {
            pixo_kit::fill_shape(ui, th, r, th.radius(7.), &th.tile);
            if let Some(path) = &item.path {
                self.icons
                    .draw(ui, &self.wake, path, content, th.radius(6.));
            }
            let edge = if item.pin { 1. } else { confirmation.max(hover) };
            if edge > 0.01 {
                pixo_kit::stroke_shape(ui, th, r.inset(0.5), th.radius(7.), th.accent.a(edge), 1.);
            }
        } else {
            let lift = if ui.st.reduce_motion { 0. } else { hover * 1.4 * (1. - confirmation) };
            let tile = rect(r.x + 4., r.cy() - 11. - lift, 22., 22.);
            if !item.path.as_deref().is_some_and(|s| {
                !self.preview && self.icons.draw(ui, &self.wake, s, tile, th.radius(5.))
            }) {
                pixo_kit::fill_shape(ui, th, tile, th.radius(5.), &th.tile);
                ui.cv
                    .text(item.glyph, tile, &TextStyle::icon(11., th.accent));
            }
            let x = tile.right() + 7.;
            let w = content.right() - x - 2.;
            ui.cv.text(
                &item.title,
                rect(x, r.y + 2., w, 17.),
                &th.text(11.5).medium().middle().trim(),
            );
            let sub = if copied {
                t("Copied")
            } else {
                item.detail.clone()
            };
            ui.cv.text(
                &sub,
                rect(x, r.y + 19., w, 14.),
                &th.text_dim(10.)
                    .middle()
                    .trim()
                    .color(if copied || item.pin {
                        th.accent
                    } else {
                        th.dim
                    }),
            );
        }
        let tip = item
            .text
            .as_deref()
            .or(item.path.as_deref())
            .unwrap_or("")
            .chars()
            .take(300)
            .collect::<String>();
        ui.tip(&hit, content, &tip);
        let (glyph, hint) = match list {
            List::History if item.pin => ("\u{E77A}", "Unpin and remove from favorites and collections"),
            List::History => ("\u{E718}", "Pin to keep it at the top"),
            List::Shelf => ("\u{E8C8}", "Copy, then paste anywhere with Ctrl+V"),
            List::Recent => ("\u{E838}", "Show in folder"),
        };
        let act = |ui: &mut Ui, i: u64, g: &str, h: &str| {
            let a = if grid {
                rect(r.x + 2., content.bottom(), r.w - 4., 20.).col(i as usize, actions, 0.)
            } else {
                rect(content.right() + 23. * i as f32, r.cy() - 12., 23., 24.)
            };
            let resp = pixo_kit::circle_button_in(
                ui,
                th,
                mix(key, 200 + i),
                a,
                g,
                10.5,
                if item.pin && i == 0 {
                    th.accent
                } else {
                    th.dim
                },
            );
            ui.tip(&resp, a, &t(h));
            resp.clicked
        };
        if let Some(clip)=item.clip {
            if act(ui,2,"\u{E8B7}","Favorite or add to collection"){
                self.open_library(ui,cx,Some(clip));return;
            }
        }
        let first = act(ui, 0, glyph, hint);
        let remove = act(
            ui,
            1,
            "\u{E711}",
            match list {
                List::Recent => "Hide from Recent (the file stays)",
                List::Shelf => "Remove from the shelf",
                List::History => "Remove",
            },
        );
        if hit.pressed {
            self.dragged = None;
        }
        if hit.held
            && hit.drag_total.y.abs() >= 8.
            && hit.drag_total.y.abs() > hit.drag_total.x.abs()
            && self.dragged != Some(key)
            && !self.preview
        {
            self.dragged = Some(key);
            if let Some(path) = &item.path {
                cx.cmds.push(Cmd::DragFiles(vec![path.into()]));
            } else if let Some(text) = &item.text {
                cx.cmds.push(Cmd::DragText(text.clone()));
            }
        }
        if remove || (hit.right_clicked && list == List::History) {
            ui.st.control_cue = Some("Eat");
            if let Some(clip) = item.clip {
                if let Some(l) = &self.live {
                    l.history.remove(clip);
                } else {
                    Arc::make_mut(&mut self.clips)
                        .clips
                        .retain(|c| c.id != clip);
                }
            } else if list == List::Shelf {
                let entry = ShelfItem {
                    path: item.path,
                    text: item.text,
                };
                if let Some(l) = &self.live {
                    l.shelf.remove(&entry);
                }
                self.shelf.retain(|s| s.item != entry);
            } else if let Some(path) = item.path {
                self.hide(cx, vec![path]);
            }
            return;
        }
        if first && list == List::History {
            if let (Some(clip), Some(l)) = (item.clip, &self.live) {
                l.history.set_pinned(clip, None);
            }
            return;
        }
        let clicked = hit.clicked && self.dragged != Some(key);
        if let Some(path) = &item.path {
            let reveal = hit.right_clicked || (first && list == List::Recent);
            if reveal || (clicked && list != List::History) {
                if !self.preview {
                    open(path, reveal);
                }
                return;
            }
        }
        if clicked || (first && list == List::Shelf) {
            if let Some(l) = &self.live {
                if let Some(clip) = item.clip {
                    if !l.history.copy_again(clip) {
                        return;
                    }
                } else {
                    l.history.ignore_for(600);
                    let wake = self.wake.clone();
                    let path = item.path;
                    let text = item.text;
                    if self.copying.is_some() {
                        return;
                    }
                    let (tx, rx) = mpsc::channel();
                    self.copying = Some(rx);
                    thread::spawn(move || {
                        let ok =
                            shelf_transfer::copy_to_clipboard(path.as_deref(), text.as_deref());
                        let _ = tx.send((key, ok));
                        wake();
                    });
                    return;
                }
                self.copied = Some((key, ui.st.time + 1.1));
                ui.wake_in(1.11);
            }
        }
    }
}
#[test]
fn file_sizes_and_search() {
    assert_eq!(size(3145728), "3.0 MB");
    assert!(matches("Studio Notes", "notes"));
    assert!(!matches("Studio Notes", "image"));
}
