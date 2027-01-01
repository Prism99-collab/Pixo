mod chat;
#[cfg(test)]
use pixo_notify::notif_history::format_at;
use super::*;
use pixo_notify::{
    notif_history::{from_person, parse_at},
    text::{initials, sense},
};
use std::collections::HashSet;

#[derive(Default)]
pub(super) enum DmPreview {
    #[default]
    Idle,
    Reading(std::sync::mpsc::Receiver<Option<String>>),
    Visible(String),
    Failed,
}

impl DmPreview {
    fn poll(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Self::Reading(rx) = self {
            *self = match rx.try_recv() {
                Ok(Some(text)) => Self::Visible(text),
                Err(TryRecvError::Empty) => return,
                _ => Self::Failed,
            };
        }
    }

    fn start(&mut self, entry: &Entry, wake: Wake) {
        if matches!(self, Self::Reading(_)) { return; }
        let (name, row) = (entry.title.clone(), entry.id.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        *self = Self::Reading(rx);
        if std::thread::Builder::new().name("flow-preview".into()).spawn(move || {
            if tx.send(pixo_notify::discord::load_preview(&name, &row)).is_ok() { wake(); }
        }).is_err() { *self = Self::Failed; }
    }
}

#[test]
fn a_late_preview_cannot_follow_the_user_into_another_chat() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut page = FlowPage::sample();
    page.dm_preview = DmPreview::Reading(rx);
    page.leave_detail();
    assert!(tx.send(Some("late".into())).is_err());
    assert!(matches!(page.dm_preview, DmPreview::Idle));
    let (tx, rx) = std::sync::mpsc::channel();
    page.dm_preview = DmPreview::Reading(rx);
    tx.send(Some("hello".into())).unwrap();
    page.dm_preview.poll();
    assert!(matches!(&page.dm_preview, DmPreview::Visible(body) if body == "hello"));
}
// Let longer translated replies borrow spare space from the shorter ones.
fn reply_widths(width: f32, needed: [f32; 3]) -> [f32; 3] {
    let equal = (width - 8.) / 3.;
    let spare = needed.map(|w| (equal - w.max(equal * 0.65)).max(0.));
    let need = needed.map(|w| (w - equal).max(0.));
    let available = spare.iter().sum::<f32>();
    let total = need.iter().sum::<f32>();
    if available == 0. || total == 0. {
        return [equal; 3];
    }
    let shift = available.min(total);
    std::array::from_fn(|i| equal + shift * (need[i] / total - spare[i] / available))
}

#[test]
fn longer_replies_borrow_room_without_overlapping() {
    for width in [268., 323., 395.] {
        let sizes = reply_widths(width, [25., 190., 80.]);
        assert!(sizes.iter().sum::<f32>() + 8. <= width + 0.001);
        assert!(sizes[1] > width / 3.);
        assert!(sizes[0] > 48.);
    }
    assert_eq!(reply_widths(323., [23., 68., 60.]), [105.; 3]);
}

fn key(e: &Entry) -> String {
    if pixo_notify::discord::is_row(&e.id){return e.id.clone();}
    let source = sense(&e.app, &e.title, &e.body, &e.title, &e.body, None);
    // Preserve the server too. Two Discord servers can both have #general.
    if let Some((_, group)) = e
        .title
        .rsplit_once(" (")
        .filter(|(_, g)| g.contains(',') && g.ends_with(')'))
    {
        return format!("{}|{}", e.app, group.trim_end_matches(')')).to_lowercase();
    }
    format!("{}|{}", e.app, source.group.unwrap_or(source.sender)).to_lowercase()
}
/// The group DM named in a Discord toast title: "Sam (Sam, Lina, Omar)" or "Sam (Trip)".
/// Channels ("#general, Server") and truncated names are not groups.
fn discord_group(title: &str) -> Option<String> {
    let (_, group) = title.strip_suffix(')')?.rsplit_once(" (")?;
    let group = group.trim();
    (!group.is_empty() && !group.starts_with('#') && !group.ends_with('…') && !group.ends_with("...")
        && !group.chars().any(char::is_control))
        .then(|| group.to_owned())
}
fn threads(entries: &[Entry], settings: &Settings, now: i64) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut ordered: Vec<_> = entries.iter().enumerate().collect();
    ordered.sort_by_key(|(_, e)| std::cmp::Reverse(e.at_ms));
    ordered.into_iter()
        .filter_map(|(i, e)| {
            if e.at_ms < (now - 3 * 86400) * 1000 || !from_person(e) {
                return None;
            }
            let k = key(e);
            if settings
                .chats_cleared
                .get(&k)
                .and_then(|s| parse_at(s))
                .is_some_and(|s| s >= e.at_ms)
                || !seen.insert(k)
            {
                return None;
            }
            Some(i)
        })
        .collect()
}
const MESSAGE_COUNT: usize = 6;

/// Rebuild only when the selection or history changes, never on every
/// animation frame. Keep the six messages shown by this compact view.
pub(super) struct ChatBody {
    messages: Vec<chat::Message>,
    latest: usize,
    // Derived from the selected notification, not from the latest sender
    // in a group. Rebuilt when either the detail or the history changes.
    source: pixo_notify::text::Sense,
}
impl ChatBody {
    fn build(entries: &[Entry], selected: &Entry, thread: &str) -> Option<Self> {
        let app = &selected.app;
        let cutoff = (now_unix() - 3 * 86400) * 1000;
        let mut items: Vec<_> = entries.iter().enumerate().filter(|(_, e)| {
            e.at_ms >= cutoff && &e.app == app && from_person(e) && key(e) == thread
        }).collect();
        items.sort_by_key(|(_, e)| std::cmp::Reverse(e.at_ms));
        let latest = items.first()?.0;
        let messages = items.into_iter().take(MESSAGE_COUNT).rev().map(|(_, e)| chat::Message::new(e)).collect();
        let source = sense(app, &selected.title, &selected.body, &selected.title, &selected.body, None);
        Some(Self { messages, latest, source })
    }
}

impl FlowPage {
    pub(super) fn select_chat(&mut self, entry_id: &str, focus: bool) -> bool {
        let mut candidates = self.entries.iter().filter(|e| e.id == entry_id);
        let Some(entry) = candidates.next() else {
            return false;
        };
        if candidates.next().is_some() || !from_person(entry) {
            return false;
        }
        let thread = key(entry);
        let Some(&head) = self.thread_indices.iter().find(|&&i| key(&self.entries[i]) == thread) else {
            return false;
        };
        // The detail presents the latest messages from this exact thread,
        // even when opened from an older notification.
        self.opened_chats.insert(thread.clone(), self.entries[head].at_ms);
        self.unread_heads.remove(&head);
        self.results_dirty = true;
        self.leave_detail();
        self.reply = self.drafts.remove(&thread).unwrap_or_default();
        self.reply_key = Some(thread);
        self.detail = Some(entry_id.to_owned());
        self.focus_reply = focus;
        true
    }
    pub(super) fn refresh(&mut self, s: &Settings) {
        if let Some(h) = &self.history {
            let current=self.detail.as_deref().filter(|id|pixo_notify::discord::is_row(id))
                .and_then(|id|self.entries.iter().find(|e|e.id==id)).cloned();
            self.chat_body = None;
            self.entries.truncate(self.history_stamp.map_or(0, |(_, n)| n));
            let (reset, added) = h.flow_delta(&mut self.history_stamp);
            let now = now_unix();
            if reset {
                self.entries = added;
                self.saved_threads = threads(&self.entries, s, now).into_iter()
                    .map(|i| (i, key(&self.entries[i]))).collect();
            } else if !added.is_empty() {
                let n = added.len();
                let mut heads: Vec<_> = threads(&added, s, now).into_iter()
                    .map(|i| (i, key(&added[i]))).collect();
                // A delayed notification must not displace a newer reply.
                let mut inserted: std::collections::HashMap<_, _> = heads.iter().enumerate()
                    .map(|(pos, (_, k))| (k.clone(), pos)).collect();
                for (i, k) in self.saved_threads.drain(..) {
                    if let Some(pos) = inserted.remove(&k) {
                        if self.entries[i].at_ms > added[heads[pos].0].at_ms {
                            heads[pos].0 = i + n;
                        }
                    } else {
                        heads.push((i + n, k));
                    }
                }
                self.entries.splice(..0, added);
                if !heads.is_sorted_by_key(|&(i, _)| std::cmp::Reverse(self.entries[i].at_ms)) {
                    heads.sort_by_key(|&(i, _)| std::cmp::Reverse(self.entries[i].at_ms));
                }
                self.saved_threads = heads;
            }
            let saved = self.entries.len();
            if let Some(n)=&self.notifications {
                let (revision,mut live)=n.unread_dms();
                self.dm_revision=revision;
                if let Some(mut e)=current {
                    if !live.iter().any(|row|row.id==e.id) && n.available() && !h.is_muted("Discord") {
                        e.body.clear();
                        live.push(e);
                    }
                }
                // A name-only toast cannot stand in for two different channels.
                let mut names = std::collections::HashMap::new();
                for row in &live {
                    *names.entry(row.title.to_lowercase()).or_insert(0usize) += 1;
                }
                live.retain(|row| self.detail.as_ref() == Some(&row.id)
                    || self.drafts.contains_key(&row.id)
                    || names[&row.title.to_lowercase()] > 1
                    || !self.entries.iter().any(|e|
                        e.app.eq_ignore_ascii_case("Discord") && e.title == row.title &&
                        e.at_ms >= row.at_ms - 30_000 && from_person(e)));
                self.entries.extend(live);
            }
            if self.tab == 3 && self.filter != 0 {
                self.waiting = h.waiting();
            }
            // Reuse the cached conversation keys. Only live rows need fresh parsing.
            let cutoff = (now - 3 * 86400) * 1000;
            self.saved_threads.retain(|(i, _)| self.entries[*i].at_ms >= cutoff);
            self.thread_indices.clear();
            self.unread_heads.clear();
            self.opened_chats.retain(|_, timestamp| *timestamp >= cutoff);
            // Reuse the same per-conversation keys used by drafts and clearing.
            // Visiting the list or searching must not mark offscreen rows read.
            for (i, k) in &self.saved_threads {
                let timestamp = self.entries[*i].at_ms;
                if s.chats_cleared.get(k).and_then(|v| parse_at(v)).is_some_and(|v| v >= timestamp) {
                    continue;
                }
                if timestamp > self.session_start_ms && timestamp > self.opened_chats.get(k).copied().unwrap_or(0) {
                    self.unread_heads.insert(*i);
                }
                self.thread_indices.push(*i);
            }
            if saved < self.entries.len() {
                let live = threads(&self.entries[saved..], s, now);
                for i in live.into_iter().map(|i| saved + i) {
                    let row = &self.entries[i];
                    if row.at_ms > self.opened_chats.get(&row.id).copied().unwrap_or(0) {
                        self.unread_heads.insert(i);
                    }
                    self.thread_indices.push(i);
                }
                self.thread_indices.sort_by_key(|&i| std::cmp::Reverse(self.entries[i].at_ms));
            }

            // Rebind the detail by identity, never by its previous list position.
            // A removed/expired conversation must not expose its draft to a
            // replacement record even if the title or short ID happens to match.
            if self.detail.is_some() && !self.detail_available() {
                self.leave_detail();
            }
            self.results.clear();
            self.results_dirty = true;
        }
    }
    fn detail_available(&self) -> bool {
        let Some(id) = &self.detail else {
            return false;
        };
        let mut matches = self.entries.iter().filter(|e| e.id == *id);
        let Some(entry) = matches.next() else {
            return false;
        };
        if matches.next().is_some() {
            return false;
        }
        match self.tab {
            1 => self.reply_key.as_ref().is_some_and(|thread| {
                from_person(entry)
                    && key(entry) == *thread
                    && self
                        .thread_indices
                        .iter()
                        .any(|i| key(&self.entries[*i]) == *thread)
            }),
            3 => self.filter == 0 || self.waiting.iter().any(|e| e.id == *id),
            _ => false,
        }
    }
    pub(super) fn chat_options(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        if circle_button(ui, th, id("flow.chats.back"), at(0., 0., 26., 26.), "\u{E72B}", 12.).clicked {
            ui.animate();
            return;
        }
        label(ui, th, at(34., 0., 280., 26.), "Chat options");
        let row = |i: f32| at(0., 30. + 35. * i, r.w, 34.);
        if let Some(&first) = self.thread_indices.first() {
            if hints::link(ui, th, row(0.), "\u{E70D}", "Open newest chat") {
                let id = self.entries[first].id.clone();
                self.select_chat(&id, false);
                ui.animate();
                return;
            }
            if !self.unread_heads.is_empty() {
                if hints::link(ui, th, row(1.), "\u{E73E}", "Mark all as read in Flow") {
                    for i in self.unread_heads.drain() {
                        let e = &self.entries[i];
                        self.opened_chats.insert(key(e), e.at_ms);
                    }
                    self.results_dirty = true;
                    self.offset = 0;
                    ui.animate();
                    return;
                }
            } else {
                ui.cv.text(&t("All caught up"), row(1.).inset_xy(28., 0.), &th.text_dim(12.).middle().trim());
            }
            if hints::link(ui, th, row(2.), "\u{ED1A}", "Hide all chats") {
                self.manage = Some(Manage::HideChats(self.thread_indices.iter().map(|&i| {
                    let e = &self.entries[i];
                    (key(e), e.at_ms)
                }).collect()));
                ui.animate();
                return;
            }
        }
        if hints::link(ui, th, row(3.), "\u{E713}", "Alert settings") {
            cx.cmds.push(Cmd::OpenPrefs("Alerts".into()));
            return;
        }
        self.manage = Some(Manage::Chats);
    }
    pub(super) fn inbox(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let chats = self.tab == 1;
        if let Some(entry) = self
            .detail
            .as_ref()
            .and_then(|s| self.entries.iter().find(|e| e.id == *s))
        {
            if circle_button(
                ui,
                th,
                id("flow.return"),
                at(0., 0., 25., 25.),
                "\u{e72b}",
                12.,
            )
            .clicked
            {
                self.leave_detail();
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
                return;
            }
            let discord = pixo_notify::discord::is_row(&entry.id);
            let can_open = discord || (!self.preview && work::can_open_notification(entry, self.notifications.as_deref()));
            let open_area = at(254., 0., 29., 26.);
            if can_open && visual::tool(ui, th, open_area, "flow.open.source", "\u{E8A7}", "Open")
                && !self.preview && !matches!(self.dm_preview, DmPreview::Reading(_)) {
                release_editor(ui, cx);
                if discord {
                    let who = entry.title.clone();
                    let channel = pixo_notify::discord::channel(&entry.id).map(str::to_owned);
                    std::thread::spawn(move || { pixo_notify::discord::open_dm(&who, channel.as_deref()); });
                } else if !work::open_notification(entry, self.notifications.as_deref(), cx) {
                    self.status = t("Unavailable");
                }
            }
            ui.cv.text(
                &entry.title,
                at(31., 0., if can_open { 216. } else { 253. }, 25.),
                &th.title(13.).middle().trim(),
            );
            if visual::tool(ui, th, at(291., 0., 31., 26.), "flow.detail.clear", "\u{E74D}",
                if chats { "Hide this chat?" } else { "Remove this notification" }) {
                release_editor(ui, cx);
                self.manage = Some(if chats {
                    let k = key(entry);
                    let latest = self.thread_indices.iter().map(|&i| &self.entries[i])
                        .find(|e| key(e) == k).unwrap_or(entry);
                    Manage::HideChats(vec![(k, latest.at_ms)])
                } else {
                    Manage::Inbox(vec![entry.clone()])
                });
                ui.animate();
                return;
            }
            let left = if chats {
                chat::badge(ui, th, &entry.app, at(1., 27., 16., 16.));
                22.
            } else { 0. };
            self.dm_preview.poll();
            let status = if self.status.is_empty() && matches!(self.dm_preview, DmPreview::Visible(_)) {
                pixo_core::loc::tr("Discord · Last visible message")
            } else if self.status.is_empty() { &entry.app } else { &self.status };
            let status_box = at(left, 26., r.w - left, 18.);
            let status_style = th.text_dim(11.).middle().trim();
            ui.cv.text(status, status_box, &status_style);
            if !self.status.is_empty() && ui.cv.measure(status, &status_style, f32::INFINITY).w > status_box.w {
                let hint = ui.interact(id("flow.reply.status"), status_box);
                ui.tip(&hint, status_box, status);
            }
            if chats {
                let Some(thread) = self.reply_key.as_ref() else { return };
                if self.chat_body.is_none() {
                    self.chat_body = ChatBody::build(&self.entries, entry, thread);
                }
                let latest = self.chat_body.as_ref().map(|c| c.latest);
                let messages = at(0., 47., r.w, 71.);
                let badge_only = pixo_notify::discord::is_row(&entry.id);
                let at_end = if badge_only {
                    match &self.dm_preview {
                        DmPreview::Visible(text) => {
                            body_view(&mut self.body_id, ui, th, messages, text, &entry.id, true)
                        }
                        DmPreview::Reading(_) => {
                            ui.cv.text(&t("Checking the selected Discord chat…"), messages,
                                &th.text_dim(11.5).center().middle().trim());
                            false
                        }
                        _ => {
                            let load = at(0., 65., 119., 30.);
                            let label = if matches!(self.dm_preview, DmPreview::Failed) {
                                "Retry"
                            } else {
                                "Load preview"
                            };
                            ui.cv.text(&t("Opens Discord and may mark this chat read."), at(128., 58., r.w-130., 44.),
                                &th.text_dim(10.5).wrap().max_lines(3).middle().trim());
                            if button(ui, th, load, label, Tone::Selected) && !self.preview && self.dispatch.is_none() {
                                if let Some(wake) = self.wake.clone() {
                                    self.dm_preview.start(entry, wake);
                                    self.status.clear();
                                    ui.animate();
                                }
                            }
                            false
                        }
                    }
                } else if let Some(body) = &self.chat_body {
                    chat::messages(ui, th, messages, &body.messages, &mut self.body_id, &entry.id)
                } else {
                    body_view(&mut self.body_id, ui, th, messages, &entry.body, &entry.id, true)
                };
                if let Some(i) = latest.filter(|i| cx.current && at_end && self.unread_heads.remove(i)) {
                    self.opened_chats.insert(thread.clone(), self.entries[i].at_ms);
                    self.results_dirty = true;
                    ui.animate();
                }
                let newest = latest.map_or(entry, |i| &self.entries[i]);
                let prompts = if newest.body.contains('?') {
                    ["Yes", "Let me check", "Not yet"]
                } else {
                    ["Thanks!", "Got it", "Sounds good"]
                };
                let widths = reply_widths(r.w, prompts.map(|s| pixo_kit::capsule_width(ui, th, &t(s))));
                let mut x = 0.;
                for (s, width) in prompts.into_iter().zip(widths) {
                    let area = at(x, 122., width, 24.);
                    x += width + 4.;
                    if button(ui, th, area, s, Tone::Plain) {
                        self.focus_reply = true;
                        chat::insert_prompt(&mut self.reply, &t(s));
                    }
                }
                // Never share the undo buffer between conversations.
                let field_id = id(&format!("flow.reply.{thread}"));
                if cx.current && std::mem::take(&mut self.focus_reply) {
                    ui.edit_state(field_id).to_end(&self.reply);
                    ui.set_focus(field_id);
                }
                let browser = pixo_notify::text::web_chat_url(&entry.app);
                let fallback;
                let source = match self.chat_body.as_ref() {
                    Some(body) => &body.source,
                    None => {
                        fallback = sense(&entry.app, &entry.title, &entry.body, &entry.title, &entry.body, None);
                        &fallback
                    }
                };
                let room = !pixo_notify::discord::is_row(&entry.id) && entry.app.eq_ignore_ascii_case("Discord")
                    && pixo_notify::reply::discord_room(&entry.title).is_some();
                // A Discord toast for a person or a group DM ("Sam (Sam, Lina, Omar)") is
                // answered by name through Discord's Quick Switcher, like Pixo 2.
                let discord_toast = !room && !pixo_notify::discord::is_row(&entry.id)
                    && entry.app.eq_ignore_ascii_case("Discord");
                let discord_group = discord_toast.then(|| discord_group(&entry.title)).flatten();
                let manual = browser.is_none() && !room && !discord_toast && !pixo_notify::discord::is_row(&entry.id)
                    && (source.group.is_some() || !matches!(
                        pixo_notify::text::chat_app_key(&entry.app).as_str(),
                        "discord" | "teams" | "whatsapp" | "telegram" | "signal" | "slack" | "messenger" | "skype"));
                let fresh_enter = ui.input.keys.iter().any(|k| {
                    k.vk == vk::ENTER && !k.repeat && !k.alt && !k.shift && !k.ctrl
                });
                let response = field(
                    ui,
                    th,
                    field_id,
                    at(0., 154., if browser.is_some() || manual { 209. } else { 220. }, 29.),
                    &mut self.reply,
                    &t("Write a reply"),
                );
                if cx.current && (response.focused || response.gained_focus) {
                    cx.cmds.push(Cmd::WantKeyboard(true));
                    cx.cmds.push(Cmd::HoldOpen(true));
                }
                let ready = !self.reply.trim().is_empty() && self.dispatch.is_none() && !matches!(self.dm_preview, DmPreview::Reading(_));
                if browser.is_none() && !manual {
                    let area = at(225., 154., 30., 29.);
                    let copy = circle_button(ui, th, id("flow.reply.copy"), area, "\u{E8C8}", 13.);
                    ui.tip(&copy, area, &t("Copy reply"));
                    if copy.clicked && !self.preview && !self.reply.trim().is_empty() {
                        self.status = t(if pixo_ui::win::set_clipboard_text(&self.reply) {
                            "Copied"
                        } else {
                            "Copy failed"
                        });
                    }
                }
                let send = button(
                    ui,
                    th,
                    if browser.is_some() || manual { at(215., 154., 108., 29.) } else { at(261., 154., 62., 29.) },
                    if self.dispatch.is_some() {
                        "…"
                    } else if browser.is_some() {
                        "Copy + open"
                    } else if manual {
                        "Copy reply"
                    } else {
                        "Send"
                    },
                    if ready { Tone::Accent } else { Tone::Plain },
                );
                if cx.current && ready && (send || (response.submitted && fresh_enter))
                {
                    if self.preview {
                        self.status = t("Preview · draft kept");
                        return;
                    }
                    if let Some(site) = browser {
                        self.status = t(if !pixo_ui::win::set_clipboard_text(&self.reply) {
                            "Copy failed. Draft kept."
                        } else if std::process::Command::new("explorer.exe").arg(site).spawn().is_ok() {
                            "Copied. Check the recipient and paste in your browser."
                        } else {
                            "Copied. Open your browser to paste."
                        });
                    } else if manual {
                        self.status = t(if pixo_ui::win::set_clipboard_text(&self.reply) {
                            "Copied. Confirm the chat and paste in the app."
                        } else { "Copy failed. Draft kept." });
                    } else if let Some(wake) = self.wake.clone() {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.dispatch = Some(rx);
                        self.status = t("Checking recipient…");
                        let body = self.reply.clone();
                        let entry = entry.clone();
                        let thread = thread.clone();
                        let sender = source.sender.clone();
                        std::thread::spawn(move || {
                            let label = if room {
                                pixo_notify::reply::send_discord_room(&entry.title, &body)
                            } else if let Some(id)=pixo_notify::discord::channel(&entry.id) {
                                pixo_notify::reply::send_discord(&entry.title,id,&body)
                            } else if pixo_notify::discord::is_row(&entry.id) {
                                pixo_notify::reply::send_discord_badge(&entry.title, &body)
                            } else if let Some(group) = &discord_group {
                                pixo_notify::reply::send_discord_chat(group, true, &body, &|| true)
                            } else if discord_toast {
                                pixo_notify::reply::send_discord_chat(&sender, false, &body, &|| true)
                            } else {pixo_notify::reply::send(&entry.app, &sender, &body)};
                            let _ = tx.send((label, thread, body));
                            wake();
                        });
                    } else {
                        self.status = t("Can't send here. Copy reply to send in the app.");
                    }
                }
            } else {
                body_view(&mut self.body_id, ui, th, at(0., 48., 323., 96.), &entry.body, &entry.id, false);
                if let Some(h) = &self.history {
                    if button(ui, th, at(0., 155., 72., 26.), "Done", Tone::Accent) {
                        h.done(&entry.id);
                        self.detail = None
                    }
                    let hours = i64::from(cx.settings.snooze_hours.clamp(1, 24));
                    let later = format!("{} {hours}h", t("Later"));
                    if button(ui, th, at(78., 155., 79., 26.), &later, Tone::Plain) {
                        h.snooze(&entry.id, (now_unix() + hours * 3600) * 1000);
                        self.detail = None
                    }
                    let muted = h.is_muted(&entry.app);
                    if button(
                        ui,
                        th,
                        at(163., 155., 82., 26.),
                        if muted { "Unmute" } else { "Mute" },
                        Tone::Plain,
                    ) {
                        if let Some(n) = &self.notifications {
                            use pixo_notify::center::AppMode;
                            let mode = if !muted {
                                AppMode::Off
                            } else if cx
                                .settings
                                .quiet_apps
                                .iter()
                                .any(|a| a.eq_ignore_ascii_case(&entry.app))
                            {
                                AppMode::Quiet
                            } else {
                                AppMode::Show
                            };
                            n.set_app_mode(&entry.app, mode);
                        } else {
                            h.mute(&entry.app, !muted)
                        }
                    }
                    if button(ui, th, at(251., 155., 72., 26.), "Copy", Tone::Plain) {
                        pixo_ui::win::set_clipboard_text(&entry.body);
                    }
                    if self.detail.is_none() {
                        self.refresh(cx.settings)
                    }
                }
            }
            return;
        }
        let labels = if chats { [t("All"), t("Unread")] } else { [t("All"), t("Waiting")] };
        if let Some(n) = pixo_kit::tab_segment(
            ui, th, id(if chats { "flow.chat.filter" } else { "flow.filter" }),
            at(0., 0., 133., 26.), &[&labels[0], &labels[1]], self.filter,
        ) {
            self.filter = n;
            if n != 0 && !chats {
                if let Some(h) = &self.history { self.waiting = h.waiting(); }
            }
            self.results_dirty = true;
            self.offset = 0;
        }
        if !chats && visual::tool(ui, th, at(258., 0., 28., 26.),
            "flow.alerts.settings", "\u{E713}", "Alert settings") {
            release_editor(ui, cx);
            cx.cmds.push(Cmd::OpenPrefs("Alerts".into()));
            return;
        }
        if chats && !self.thread_indices.is_empty() {
            let more = at(295., 0., 27., 26.);
            let hit = circle_button(ui, th, id("flow.chat.options"), more, "\u{E712}", 14.);
            ui.tip(&hit, more, &t("Chat options"));
            if hit.clicked {
                release_editor(ui, cx);
                self.manage = Some(Manage::Chats);
                ui.animate();
                return;
            }
        }
        if edit(ui, cx, at(140., 0., if chats { 149. } else { 111. }, 26.), "Search", &mut self.query) {
            self.results_dirty = true;
            self.offset = 0
        }
        let waiting = !chats && self.filter == 1;
        if self.results_dirty {
            let mut list: Vec<usize> = if chats {
                self.thread_indices.iter().copied()
                    .filter(|i| self.filter == 0 || self.unread_heads.contains(i)).collect()
            } else if waiting {
                (0..self.waiting.len()).collect()
            } else {
                (0..self.entries.len()).filter(|&i|!pixo_notify::discord::is_row(&self.entries[i].id)).collect()
            };
            if !self.query.is_empty() {
                let q = self.query.to_lowercase();
                let src = if waiting {
                    &self.waiting
                } else {
                    &self.entries
                };
                list.retain(|i| {
                    let e = &src[*i];
                    [&e.title, &e.app, &e.body]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&q))
                })
            }
            if chats && self.query.is_empty() && self.filter == 0 {
                chat::compact(self, &mut list);
            }
            self.results = list;
            self.results_dirty = false;
        }
        if !chats && !self.results.is_empty() {
            let area = at(295., 0., 27., 26.);
            if visual::tool(ui, th, area, "flow.clear_results", "\u{E74D}", "Clear matching notifications") {
                let src = if waiting { &self.waiting } else { &self.entries };
                let selected = self.results.iter().filter_map(|&i| src.get(i).cloned()).collect();
                release_editor(ui, cx);
                self.manage = Some(Manage::Inbox(selected));
                return;
            }
        }
        if self.results.is_empty() {
            self.inbox_help(ui, cx, r);
            return;
        }
        let area = at(0., 33., 323., 151.);
        self.scroll(ui, area, self.results.len(), 3);
        self.scroll_marker(ui, th, area, self.results.len(), 3);
        for (j, &index) in self.results.iter().skip(self.offset).take(3).enumerate() {
            let e = if waiting {
                &self.waiting[index]
            } else {
                &self.entries[index]
            };
            let y = 33. + j as f32 * 52.;
            let rr = at(0., y, 285., 47.);
            let resp = ui.interact(id(&format!("flow.inbox.{}", e.id)), rr);
            let action_rect = at(291., y + 8., 31., 31.);
            if chats {
                let hot = ui.feedback(pixo_ui::mix(id("flow.chat.row"), j as u64), &resp, 0.7);
                let unread = self.unread_heads.contains(&index);
                let draft = if self.drafts.is_empty() { None } else { self.drafts.get(&key(e)).map(String::as_str) };
                chat::row(ui, th, rr, e, unread, draft, hot);
                if unread {
                    ui.tip(&resp, rr, &t("Unread in Flow"));
                }
                ui.cv.fill_oval(action_rect, visual::accent(th).a(0.09 + hot * 0.08));
            } else {
                notification_row(ui, th, rr, e, resp.hovered);
                if resp.hovered {
                    let opens = !self.preview && work::can_open_notification(e, self.notifications.as_deref());
                    ui.tip(&resp, rr, pixo_core::loc::tr(if opens { "Open" } else { "Details" }));
                }
            }
            let action = circle_button(
                ui,
                th,
                id(&format!("flow.quick.{}", e.id)),
                action_rect,
                if chats { "\u{E97A}" } else { "\u{E712}" },
                if chats { 15. } else { 14. },
            );
            ui.tip(
                &action,
                action_rect,
                &t(if chats {
                    "Write a reply"
                } else {
                    "Details"
                }),
            );
            if resp.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }

            if resp.clicked || action.clicked {
                release_editor(ui, cx);
                let entry_id = e.id.clone();
                if chats {
                    self.select_chat(&entry_id, action.clicked);
                    ui.animate();
                    return;
                }
                // Preserve the exact history entry when Windows can only open
                // the app. The menu button always stays in Flow for snooze,
                // mute, removal and the full text.
                if resp.clicked && !self.preview {
                    let _ = work::open_notification(e, self.notifications.as_deref(), cx);
                }
                self.detail = Some(entry_id);
                self.status.clear();
                self.reply.clear();
                ui.animate();
                return;
            }
            if resp.right_clicked && !self.preview {
                pixo_ui::win::set_clipboard_text(&e.body);
            }
        }
    }
}
fn notification_row(ui: &mut Ui, th: &Theme, rr: Rect, e: &Entry, hovered: bool) {
    tile(ui, th, rr, hovered);
    let at = |x, y, w, h| rect(rr.x + x, rr.y + y, w, h);
    let y = 0.;
    let (red, green, blue) = pixo_notify::text::brand_color(&e.app)
        .unwrap_or_else(|| pixo_notify::text::person_color(&e.app));
    let tint = if th.quiet {
        th.accent
    } else {
        pixo_ui::rgb((red as u32) << 16 | (green as u32) << 8 | blue as u32).mix(th.ink, 0.34)
    };
    ui.cv.fill_oval(at(5., y + 8., 31., 31.), tint.a(0.10));
    if e.is_alert() {
        visual::mark(ui, at(5., y + 8., 31., 31.), "\u{EA8F}", tint, 15.);
    } else if matches!(pixo_notify::text::chat_app_key(&e.app).as_str(),
        "discord" | "whatsapp" | "teams" | "telegram" | "slack" | "skype") {
        ui.push_zoom(1.6, at(5., y + 8., 31., 31.).center());
        chat::badge(ui, th, &e.app, at(12.5, y + 15.5, 16., 16.));
        ui.pop();
    } else {
        ui.cv.text(
            &initials(&e.app),
            at(3., y, 37., 47.),
            &th.title(13.).middle().center().trim().color(tint),
        );
    }
    // A short sender label should leave room for the message.
    // Use one line even for multiline notifications and pasted links.
    let body = e.body.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let app = th.text_dim(10.).middle().trim();
    let width = if body.is_empty() { 236. } else {
        (ui.cv.measure(&e.app, &app, f32::INFINITY).w.ceil() + 1.).min(85.)
    };
    if !e.app.is_empty() {
        ui.cv.text(&e.app, at(43., y + 23., width, 19.), &app);
    }
    if !body.is_empty() {
        let start = if e.app.is_empty() {
            43.
        } else {
            ui.cv.fill_oval(at(48. + width, y + 31., 2., 2.), th.dim);
            55. + width
        };
        ui.cv.text(body, at(start, y + 23., 279. - start, 19.),
            &th.text(11.).middle().trim().color(th.dim.mix(th.ink, 0.26)));
    }
    let age = (now_unix() - e.at_ms / 1000).max(0);
    let when = match age {
        0..60 => t("Now"),
        60..3600 => format!("{}m", age / 60),
        3600..86400 => format!("{}h", age / 3600),
        _ => format!("{}d", age / 86400),
    };
    let stamp = th.text_dim(10.).middle().right().trim();
    let time_w = (ui.cv.measure(&when, &stamp, f32::INFINITY).w.ceil() + 1.).min(71.);
    ui.cv.text(&when, at(279. - time_w, y + 4., time_w, 19.), &stamp);
    ui.cv.text(
        &e.title,
        at(43., y + 4., 228. - time_w, 19.),
        &th.text(12.).medium().middle().trim(),
    );
}
fn body_view(previous: &mut String, ui: &mut Ui, th: &Theme, r: Rect, s: &str, key: &str, chat: bool) -> bool {
    let style = th.text(12.).wrap();
    let height = ui.cv.measure(s, &style, r.w - 10.).h.ceil();
    let sc = id("flow.body");
    let scroll = ui.st.scroll(sc);
    let follow = chat && (previous != key || (scroll.at_bottom() && scroll.content != height));
    scroll.viewport = r.h;
    scroll.content = height;
    if previous != key || follow {
        key.clone_into(previous);
        scroll.jump(if follow { scroll.max() } else { 0. });
    }
    ui.scroll_begin(sc, r);
    ui.cv.text(s, rect(r.x, r.y, r.w - 10., height), &style);
    ui.scroll_end(sc, r, height, &th.accent.into());
    let scroll = ui.st.scroll(sc);
    scroll.y >= scroll.max() - 1.
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appended_messages_preserve_the_reply_target() {
        let dir = std::env::temp_dir().join(format!("pixo-flow-delta-{}", std::process::id()));
        let h = Arc::new(History::in_folder(&dir));
        let mut page = FlowPage::default().with_history(h.clone());
        let settings = Settings::default();
        let now = now_unix() * 1000;
        assert!(h.add(now - 3000, "Discord", "Sam", "hello"));
        page.refresh(&settings);
        let original = page.entries[0].id.clone();
        assert!(page.open_reply(&original));
        page.reply = "Sam only".into();
        assert!(h.add(now - 1000, "Discord", "Alex", "hi"));
        page.refresh(&settings);
        assert_eq!(page.thread_indices, threads(&page.entries, &settings, now_unix()));
        assert_eq!(page.detail.as_deref(), Some(original.as_str()));
        assert_eq!(page.reply, "Sam only");
        assert!(h.add(now, "Discord", "Sam", "hello again"));
        page.refresh(&settings);
        assert_eq!(page.thread_indices, threads(&page.entries, &settings, now_unix()));
        assert_eq!(page.reply, "Sam only");
        h.clear();
        page.refresh(&settings);
        assert!(page.detail.is_none() && page.reply.is_empty());
        assert!(h.flush(3000));
    }

    #[test]
    fn compact_conversation_shows_the_latest_six_in_order_for_one_recipient() {
        let now = now_unix() * 1000;
        let mut entries: Vec<_> = (0..8).map(|i| Entry {
            app: "Teams".into(), title: "Lee".into(), body: format!("Message {i}"),
            id: format!("item-{i}"), at_ms: now - (8-i) * 1000,
        }).collect();
        entries.swap(7, 3);
        entries.push(Entry {
            app: "Teams".into(), title: "Maya".into(), body: "Another conversation".into(),
            id: "other".into(), at_ms: now,
        });
        let body = ChatBody::build(&entries, &entries[0], &key(&entries[0])).unwrap();
        assert_eq!(body.latest, 3);
        assert_eq!(body.messages.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), [
            "Message 2", "Message 3", "Message 4", "Message 5", "Message 6", "Message 7",
        ]);
    }

    #[test]
    fn same_channel_different_servers() {
        let mut e = Entry {
            app: "Discord".into(),
            title: "Sam (#general, Design)".into(),
            body: "Hello".into(),
            ..Default::default()
        };
        let a = key(&e);
        e.title = "Alex (#general, Design)".into();
        assert_eq!(key(&e), a);
        e.title = "Sam (#general, Music)".into();
        assert_ne!(key(&e), a);
    }
    #[test]
    fn drafts_follow_the_exact_thread_and_fail_closed_for_missing_or_ambiguous_records() {
        let mut page = FlowPage::default();
        for name in ["Sam", "Alex"] {
            page.entries.push(Entry {
                id: name.into(),
                title: name.into(),
                app: "Discord".into(),
                body: "hello".into(),
                at_ms: now_unix() * 1000,
            });
        }
        page.thread_indices = vec![0, 1];
        assert!(page.open_reply("Sam") && page.focus_reply);
        page.reply = "Only for Sam".into();
        page.switch(2);
        assert!(page.open_reply("Alex"));
        assert!(page.reply.is_empty());
        assert!(!page.open_reply("gone"));
        assert!(page.open_reply("Sam"));
        assert_eq!(page.reply, "Only for Sam");
        page.entries.push(page.entries[0].clone());
        assert!(!page.open_reply("Sam"));
        assert!(page.detail.is_none() && page.reply.is_empty());
    }
    #[test]
    fn reply_enter_dispatches_once_and_repeated_keys_keep_the_draft() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(440, 218, 1.).unwrap();
        let mut p = FlowPage::sample();
        p.entries.push(Entry {
            id: "sample".into(),
            title: "Sam".into(),
            app: "Discord".into(),
            body: "Hello".into(),
            at_ms: now_unix() * 1000,
        });
        p.thread_indices = vec![0];
        assert!(p.open_reply("sample"));
        p.reply = "Can you hear me?".into();
        let th = Theme::for_key("mono", 12);
        let mut settings = Settings::default();
        let mut st = pixo_ui::UiState::default();
        for (i, repeat) in [true, false, true].into_iter().enumerate() {
            let mut input = pixo_ui::Input::default();
            input.focused = true;
            input.keys.push(pixo_ui::KeyPress {
                vk: vk::ENTER, ctrl: false, alt: false, shift: false, repeat,
            });
            p.status.clear();
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut st, i as f64);
            p.draw(&mut ui, &mut Cx {
                settings: &mut settings, th: &th, current: true,
                menu: &mut Default::default(), cmds: &mut Vec::new(),
            }, rect(0.,0.,440.,218.));
            off.end(&gfx,ui.end()).unwrap();
            assert_eq!(!p.status.is_empty(), !repeat);
            assert_eq!(p.reply, "Can you hear me?");
            assert!(p.dispatch.is_none());
        }
    }
    #[test]
    fn conversations() {
        let now = 1_800_000_000;
        let mut settings = Settings::default();
        let e = Entry {
            at_ms: now * 1000,
            title: "Sam".into(),
            body: "Hello".into(),
            app: "WhatsApp".into(),
            ..Default::default()
        };
        let old = Entry {
            at_ms: (now - 4 * 86400) * 1000,
            title: "Alex".into(),
            ..e.clone()
        };
        let newer = Entry { at_ms: e.at_ms + 10, ..e.clone() };
        assert_eq!(threads(&[e.clone(), newer], &settings, now), vec![1]);
        let dm = |id: &str| Entry { app: "Discord".into(), id: format!("discord-dm:{id}"), ..e.clone() };
        assert_eq!(threads(&[dm("123456789012345"), dm("223456789012345")], &settings, now), vec![0, 1]);
        let list = [e.clone(), e.clone(), old];
        assert_eq!(threads(&list, &settings, now), vec![0]);
        settings.chats_cleared.insert(key(&e), format_at(now * 1000));
        assert!(threads(&list, &settings, now).is_empty());
        settings.chats_cleared.insert(key(&e), format_at(e.at_ms + 456));
        let same = Entry { at_ms: e.at_ms + 456, ..e.clone() };
        let next = Entry { at_ms: e.at_ms + 457, ..e };
        assert_eq!(threads(&[same, next], &settings, now), vec![1]);
    }
}
