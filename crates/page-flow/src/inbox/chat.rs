//! Presentation only. A Windows toast has a display name, never a Discord channel ID.
use super::*;
use pixo_ui::Color;

/// Don't list yesterday's read toast as another person next to a fresh unread
/// DM. Keep both records searchable. Never join histories, drafts or targets by
/// name, and show both when a name is ambiguous.
pub(super) fn compact(page: &FlowPage, list: &mut Vec<usize>) {
    let mut live = std::collections::HashMap::new();
    for &i in &page.thread_indices {
        let e = &page.entries[i];
        if pixo_notify::discord::is_row(&e.id) {
            live.entry(&e.title)
                .and_modify(|value| *value = None)
                .or_insert(Some(e.at_ms));
        }
    }
    if live.is_empty() {
        return;
    }
    list.retain(|i| {
        let e = &page.entries[*i];
        !e.app.eq_ignore_ascii_case("Discord")
            || pixo_notify::discord::is_row(&e.id)
            || page.unread_heads.contains(i)
            || !matches!(live.get(&e.title), Some(Some(ts)) if *ts > e.at_ms)
            || e.title.contains(" (")
            || page.drafts.contains_key(&key(e))
    });
}

pub(super) fn insert_prompt(draft: &mut String, prompt: &str) {
    if !draft.is_empty() && !draft.ends_with(char::is_whitespace) {
        draft.push(' ');
    }
    draft.push_str(prompt);
}

fn ink(th: &Theme, (r, g, b): (u8, u8, u8)) -> Color {
    if th.quiet {
        return th.ink;
    }
    pixo_ui::rgb((r as u32) << 16 | (g as u32) << 8 | b as u32)
}

/// Tiny service marks are drawn locally, even if Windows omitted the app icon.
pub(super) fn badge(ui: &mut Ui, th: &Theme, app: &str, r: Rect) {
    let tint = pixo_notify::text::brand_color(app).map_or(th.accent, |c| ink(th, c));
    let glyph = if tint.luma() > 0.62 {
        pixo_ui::rgb(0x10131a)
    } else {
        pixo_ui::rgb(0xffffff)
    };
    ui.cv.fill_oval(r, tint);
    let app = pixo_notify::text::chat_app_key(app);
    if app == "discord" {
        let (x, y) = (r.cx(), r.cy());
        ui.cv
            .fill_rrect(rect(x - 5.5, y - 3.3, 11., 6.6), 3., glyph);
        for side in [-1., 1.] {
            ui.cv
                .fill_oval(rect(x + side * 3.8 - 1.75, y, 3.5, 4.), glyph);
            ui.cv
                .fill_oval(rect(x + side * 2. - 1., y - 1.3, 2., 2.4), tint);
        }
    } else {
        let icon = match app.as_str() {
            "whatsapp" | "skype" => "\u{E717}",
            "telegram" => "\u{E724}",
            "teams" => "\u{E716}",
            "slack" => "\u{E8BC}",
            _ => "\u{E8BD}",
        };
        visual::mark(ui, r, icon, glyph, 9.);
    }
}

pub(super) fn row(
    ui: &mut Ui,
    th: &Theme,
    r: Rect,
    e: &Entry,
    unread: bool,
    draft: Option<&str>,
    hot: f32,
) {
    let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
    let accent = visual::accent(th);
    let tint = ink(th, pixo_notify::text::person_color(&e.title)).mix(th.ink, 0.34);
    if unread || hot > 0. {
        ui.cv.fill_rrect(
            r,
            9.,
            accent.a(if unread {
                0.095 + hot * 0.045
            } else {
                hot * 0.08
            }),
        );
    }
    let avatar = at(5., 6., 33., 33.);
    ui.cv.fill_oval(avatar, tint.a(0.18));
    ui.cv.text(
        &initials(&e.title),
        avatar,
        &th.title(12.5).middle().center().color(tint).trim(),
    );
    ui.cv.fill_oval(at(23., 24., 19., 19.), th.top);
    badge(ui, th, &e.app, at(24.5, 25.5, 16., 16.));
    let age = (now_unix() - e.at_ms / 1000).max(0);
    let when = match age {
        0..60 => t("Now"),
        60..3600 => format!("{}m", age / 60),
        3600..86400 => format!("{}h", age / 3600),
        _ => format!("{}d", age / 86400),
    };
    let stamp = th.text_dim(10.5).middle().trim();
    let time_w = (ui.cv.measure(&when, &stamp, f32::INFINITY).w.ceil() + 2.).min(66.);
    let time_x = r.w - 5. - time_w;
    ui.cv
        .text(&when, at(time_x, 4., time_w, 19.), &stamp.clone().right());
    let service = if draft.is_some() {
        t("Draft")
    } else {
        e.app.clone()
    };
    let service_w = (ui.cv.measure(&service, &stamp, f32::INFINITY).w.ceil() + 2.).min(76.);
    let service_x = time_x - 10. - service_w;
    ui.cv.text(
        &service,
        at(service_x, 4., service_w, 19.),
        &stamp
            .right()
            .color(if draft.is_some() { accent } else { th.dim }),
    );
    let start = if unread {
        ui.cv.fill_oval(at(48., 10., 6., 6.), accent);
        59.
    } else {
        48.
    };
    ui.cv.text(
        &e.title,
        at(start, 3., service_x - start - 6., 20.),
        &th.title(12.5).middle().trim(),
    );
    let body = draft.unwrap_or(&e.body);
    let line = body
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("");
    let preview = if draft.is_none() && pixo_notify::discord::is_row(&e.id) {
        if line.starts_with("Last seen unread") {
            pixo_core::loc::tr("Last seen unread in Discord")
        } else if line.starts_with("Unread direct message") {
            pixo_core::loc::tr("Unread message · Open Discord")
        } else {
            line
        }
    } else {
        line
    };
    ui.cv.text(
        preview,
        at(48., 23., r.w - 54., 19.),
        &th.text(11.5)
            .middle()
            .trim()
            .color(th.dim.mix(th.ink, if unread { 0.78 } else { 0.3 })),
    );
}

pub(super) struct Message {
    pub text: String,
    time: String,
    sender: String,
}
impl Message {
    pub fn new(e: &Entry) -> Self {
        let local = pixo_core::time::local_from_unix(e.at_ms / 1000);
        let sender = if e.title.contains(" (") {
            sense(&e.app, &e.title, &e.body, &e.title, &e.body, None).sender
        } else {
            String::new()
        };
        Self {
            text: e.body.clone(),
            time: format!("{:02}:{:02}", local.hour, local.minute),
            sender,
        }
    }
}

pub(super) fn messages(
    ui: &mut Ui,
    th: &Theme,
    r: Rect,
    rows: &[Message],
    previous: &mut String,
    key: &str,
) -> bool {
    let style = th.text(12.).wrap();
    let width = r.w - 65.;
    // The compact view holds at most six messages. Use the renderer's text
    // cache so changing fonts immediately updates wrapping and the scrollbar.
    let mut heights = [0.; super::MESSAGE_COUNT];
    for (height, row) in heights.iter_mut().zip(rows) {
        let h = ui.cv.measure(&row.text, &style, width).h.ceil().max(16.);
        *height = h + 12. + if row.sender.is_empty() { 0. } else { 15. };
    }
    let height = heights.iter().sum::<f32>();
    let id = id("flow.body");
    let scroll = ui.st.scroll(id);
    let follow = previous != key || (scroll.at_bottom() && scroll.content != height);
    scroll.viewport = r.h;
    scroll.content = height;
    if follow {
        key.clone_into(previous);
        scroll.jump(scroll.max());
    }
    ui.scroll_begin(id, r);
    let top_edge = r.y + ui.st.scroll(id).y;
    let mut y = r.y;
    for (row, h) in rows.iter().zip(heights) {
        if y + h <= top_edge || y >= top_edge + r.h {
            y += h;
            continue;
        }
        ui.cv
            .fill_rrect(rect(r.x, y, r.w - 11., h - 3.), 7., th.ink.a(0.06));
        ui.cv.text(
            &row.time,
            rect(r.right() - 54., y + 4., 36., 16.),
            &th.text_dim(10.).right().middle().trim(),
        );
        let mut top = y + 4.;
        if !row.sender.is_empty() {
            ui.cv.text(
                &row.sender,
                rect(r.x + 9., top, width, 15.),
                &th.text(11.).semibold().color(visual::accent(th)).trim(),
            );
            top += 15.;
        }
        ui.cv.text(
            &row.text,
            rect(r.x + 9., top, width, y + h - 4. - top),
            &style,
        );
        y += h;
    }
    ui.scroll_end(id, r, height, &th.accent.into());
    let scroll = ui.st.scroll(id);
    scroll.y >= scroll.max() - 1.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_reply_never_replaces_existing_draft() {
        for (before, after) in [
            ("", "Got it"),
            ("Hi", "Hi Got it"),
            ("Hi ", "Hi Got it"),
            ("Hi\n", "Hi\nGot it"),
        ] {
            let mut reply = before.to_owned();
            insert_prompt(&mut reply, "Got it");
            assert_eq!(reply, after);
        }
    }

    #[test]
    fn one_live_dm_supersedes_old_preview_without_retargeting() {
        let mut page = FlowPage::sample();
        let live = Entry {
            app: "Discord".into(),
            title: "Sam".into(),
            id: "discord-dm:123456789012345".into(),
            at_ms: now_unix() * 1000,
            body: "Unread direct message".into(),
        };
        let old = Entry {
            id: "toast".into(),
            at_ms: live.at_ms - 22 * 3600 * 1000,
            body: "hey".into(),
            ..live.clone()
        };
        let other = Entry {
            id: "another".into(),
            app: "Teams".into(),
            ..old.clone()
        };
        page.entries = vec![live.clone(), old.clone(), other];
        page.thread_indices = vec![0, 1, 2];
        let visible = |p: &FlowPage| {
            let mut list = p.thread_indices.clone();
            compact(p, &mut list);
            list
        };
        assert_eq!(visible(&page), [0, 2]);
        assert!(page.open_reply("toast"));
        page.reply = "For the toast only".into();
        assert!(page.open_reply(&live.id));
        assert_eq!(page.reply_key.as_deref(), Some(live.id.as_str()));
        assert!(page.reply.is_empty());
        assert_eq!(visible(&page), [0, 1, 2]);
        page.drafts.clear();
        page.unread_heads.insert(1);
        assert_eq!(visible(&page), [0, 1, 2]);
        page.unread_heads.clear();
        page.entries.push(Entry {
            id: "discord-dm:223456789012345".into(),
            ..live
        });
        page.thread_indices.push(3);
        assert_eq!(visible(&page), [0, 1, 2, 3]);
    }
}
