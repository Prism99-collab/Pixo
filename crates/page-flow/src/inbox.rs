use super::*;
use pixo_notify::{
    notif_history::{from_person, parse_at, format_at},
    text::{initials, sense},
};
use std::collections::HashSet;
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
        if !self
            .thread_indices
            .iter()
            .any(|i| key(&self.entries[*i]) == thread)
        {
            return false;
        }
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
                let replaced: HashSet<_> = heads.iter().map(|(_, k)| k.clone()).collect();
                heads.extend(self.saved_threads.drain(..)
                    .filter(|(_, k)| !replaced.contains(k)).map(|(i, k)| (i + n, k)));
                self.saved_threads = heads;
                self.entries.splice(..0, added);
            }
            let saved = self.entries.len();
            if let Some(n)=&self.notifications {
                let (revision,mut live)=n.unread_dms();
                self.dm_revision=revision;
                if let Some(mut e)=current {
                    if !live.iter().any(|row|row.id==e.id) && n.available() && !h.is_muted("Discord") {
                        e.body=t("Open Discord to read this conversation.");
                        live.push(e);
                    }
                }
                // A name-only toast cannot stand in for two different channels.
                let mut names = std::collections::HashMap::new();
                for row in &live {
                    *names.entry(row.title.to_lowercase()).or_insert(0usize) += 1;
                }
                live.retain(|row| self.detail.as_ref() == Some(&row.id)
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
            self.thread_indices.extend(self.saved_threads.iter().filter_map(|(i, k)| {
                let cleared = s.chats_cleared.get(k).and_then(|v| parse_at(v));
                (!cleared.is_some_and(|v| v >= self.entries[*i].at_ms)).then_some(*i)
            }));
            if saved < self.entries.len() {
                let live = threads(&self.entries[saved..], s, now);
                self.thread_indices.extend(live.into_iter().map(|i| saved + i));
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
    pub(super) fn unread(&self) -> usize {
        self.thread_indices
            .iter()
            .filter(|i| self.entries[**i].at_ms > self.seen_ms)
            .count()
    }
    pub(super) fn inbox(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let chats = self.tab == 1;
        if chats && cx.current && self.visible && self.detail.is_none() {
            self.new_chats = 0;
            if let Some(i) = self.thread_indices.first() {
                self.seen_ms = self.seen_ms.max(self.entries[*i].at_ms);
            }
        }
        if let Some(entry) = self
            .detail
            .as_ref()
            .and_then(|s| self.entries.iter().find(|e| e.id == *s))
            .cloned()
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
            let channel=pixo_notify::discord::channel(&entry.id);
            if pixo_notify::discord::is_row(&entry.id) {
                if button(ui, th, at(180.,0.,61.,25.), "Open", Tone::Selected) && !self.preview {
                    let who=entry.title.clone();
                    let channel=channel.map(str::to_owned);
                    std::thread::spawn(move||{pixo_notify::discord::open_dm(&who,channel.as_deref());});
                    self.status=t("Check the conversation in Discord.");
                }
            }
            ui.cv.text(
                &entry.title,
                at(31., 0., if pixo_notify::discord::is_row(&entry.id){143.}else{209.}, 25.),
                &th.title(13.).middle().trim(),
            );
            if button(ui, th, at(246., 0., 76., 25.), "Clear", Tone::Plain) {
                if chats {
                    let k = key(&entry);
                    let latest = self.thread_indices.iter().map(|&i| &self.entries[i])
                        .find(|e| key(e) == k).unwrap_or(&entry);
                    cx.settings.chats_cleared.insert(k, format_at(latest.at_ms));
                    cx.cmds.push(Cmd::SettingsChanged)
                } else if let Some(h) = &self.history {
                    h.remove_where(|e| e.id == entry.id)
                }
                self.reply.clear();
                self.leave_detail();
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
                self.refresh(cx.settings);
                return;
            }
            ui.cv.text(
                if self.status.is_empty() {
                    &entry.app
                } else {
                    &self.status
                },
                at(0., 28., 323., 16.),
                &th.text_dim(11.).middle().trim(),
            );
            if chats {
                let thread = key(&entry);
                let mut items: Vec<_> = self
                    .entries
                    .iter()
                    .filter(|e| {
                        e.at_ms >= (now_unix() - 3 * 86400) * 1000
                            && e.app == entry.app
                            && from_person(e)
                            && key(e) == thread
                    })
                    .collect();
                items.sort_by_key(|e| std::cmp::Reverse(e.at_ms));
                let body = items.into_iter().take(6).map(|e| e.body.as_str()).rev().collect::<Vec<_>>().join("\n");
                body_view(&mut self.body_id, ui, th, at(0., 47., 323., 67.), &body, &entry.id);
                let prompts = if entry.body.contains('?') {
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
                        self.reply = t(s)
                    }
                }
                // Never share the undo buffer between conversations.
                let field_id = id(&format!("flow.reply.{thread}"));
                if cx.current && std::mem::take(&mut self.focus_reply) {
                    ui.edit_state(field_id).to_end(&self.reply);
                    ui.set_focus(field_id);
                }
                let browser = pixo_notify::text::web_chat_url(&entry.app);
                let source = sense(&entry.app, &entry.title, &entry.body, &entry.title, &entry.body, None);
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
                    at(0., 154., if browser.is_some() || manual { 209. } else { 193. }, 29.),
                    &mut self.reply,
                    &t("Write a reply"),
                );
                if cx.current && (response.focused || response.gained_focus) {
                    cx.cmds.push(Cmd::WantKeyboard(true));
                    cx.cmds.push(Cmd::HoldOpen(true));
                }
                if browser.is_none() && !manual && button(ui, th, at(198., 154., 58., 29.), "Copy", Tone::Plain)
                    && !self.reply.trim().is_empty()
                {
                    self.status = t(if pixo_ui::win::set_clipboard_text(&self.reply) {
                        "Copied"
                    } else {
                        "Copy failed"
                    });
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
                    Tone::Accent,
                );
                if cx.current && (send || (response.submitted && fresh_enter))
                    && self.dispatch.is_none()
                    && !self.reply.trim().is_empty()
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
                                pixo_notify::reply::send_discord_chat(&source.sender, false, &body, &|| true)
                            } else {pixo_notify::reply::send(&entry.app, &source.sender, &body)};
                            let _ = tx.send((label, thread, body));
                            wake();
                        });
                    }
                }
            } else {
                body_view(&mut self.body_id, ui, th, at(0., 48., 323., 96.), &entry.body, &entry.id);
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
        if chats {
            label(ui, th, at(0., 0., 67., 26.), "Chats");
            if let Some(&first) = self.thread_indices.first().filter(|_| self.query.is_empty()) {
                let open = at(73., 0., 26., 26.);
                let hit = circle_button(ui, th, id("flow.newest"), open, "\u{E70D}", 12.);
                ui.tip(&hit, open, &t("Open newest chat"));
                if hit.clicked {
                    let entry_id = self.entries[first].id.clone();
                    self.select_chat(&entry_id, false);
                    ui.animate();
                    return;
                }
                let clear = at(103., 0., 26., 26.);
                let hit = circle_button(ui, th, id("flow.clear_chats"), clear, "\u{E74D}", 12.);
                ui.tip(&hit, clear, &t("Hide chats until the next message. Keep notification history."));
                if hit.clicked && !self.preview {
                    for &index in &self.thread_indices {
                        let e = &self.entries[index];
                        cx.settings.chats_cleared.insert(key(e), format_at(e.at_ms));
                    }
                    cx.cmds.push(Cmd::SettingsChanged);
                    self.refresh(cx.settings);
                    self.offset = 0;
                    ui.animate();
                    return;
                }
            }
        } else if let Some(n) = pixo_kit::tab_segment(
            ui,
            th,
            id("flow.filter"),
            at(0., 0., 149., 26.),
            &[&t("All"), &t("Waiting")],
            self.filter,
        ) {
            self.filter = n;
            if n != 0 {
                if let Some(h) = &self.history { self.waiting = h.waiting(); }
            }
            self.results_dirty = true;
            self.offset = 0
        }
        if edit(ui, cx, at(156., 0., if chats { 167. } else { 132. }, 26.), "Search", &mut self.query) {
            self.results_dirty = true;
            self.offset = 0
        }
        let waiting = !chats && self.filter == 1;
        if self.results_dirty {
            let mut list = if chats {
                self.thread_indices.clone()
            } else if waiting {
                (0..self.waiting.len()).collect()
            } else {
                (0..self.entries.len()).filter(|&i|pixo_notify::discord::channel(&self.entries[i].id).is_none()).collect()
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
            self.results = list;
            self.results_dirty = false;
        }
        if !chats && !self.results.is_empty() {
            let area = at(295., 0., 27., 26.);
            let clear = circle_button(ui, th, id("flow.clear_results"), area, "\u{E74D}", 13.);
            ui.tip(&clear, area, &t("Clear matching notifications"));
            if clear.clicked {
                let src = if waiting { &self.waiting } else { &self.entries };
                let selected = self.results.iter().filter_map(|&i| src.get(i).cloned()).collect();
                self.manage = Some(Manage::Inbox(selected));
                return;
            }
        }
        if self.results.len() < 3 {
            let tab = self.tab;
            self.inbox_help(ui, cx, r);
            if self.results.is_empty() || self.results_dirty || self.tab != tab {
                return;
            }
        }
        self.scroll(ui, r, self.results.len(), 3);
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
            let action = circle_button(
                ui,
                th,
                id(&format!("flow.quick.{}", e.id)),
                action_rect,
                if chats { "\u{E97A}" } else { "\u{E711}" },
                if chats { 14. } else { 11. },
            );
            ui.tip(
                &action,
                action_rect,
                &t(if chats {
                    "Write a reply"
                } else {
                    "Remove this notification"
                }),
            );
            if resp.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }

            tile(ui, th, rr, resp.hovered);
            let (red, green, blue) = if chats {
                pixo_notify::text::person_color(&e.title)
            } else {
                pixo_notify::text::brand_color(&e.app)
                    .unwrap_or_else(|| pixo_notify::text::person_color(&e.app))
            };
            let tint = if th.quiet {
                th.accent
            } else {
                pixo_ui::rgb((red as u32) << 16 | (green as u32) << 8 | blue as u32).mix(th.ink, 0.34)
            };
            ui.cv.fill_oval(at(1., y + 4., 39., 39.), pixo_ui::Paint::glow(tint.a(0.33)));
            ui.cv.text(
                &initials(if chats { &e.title } else { &e.app }),
                at(3., y, 37., 47.),
                &th.title(13.).middle().center().trim().color(tint),
            );
            ui.cv.text(
                &e.title,
                at(43., y + 4., 191., 19.),
                &th.text(12.).semibold().middle().trim(),
            );
            ui.cv.text(
                &e.app,
                at(43., y + 23., 68., 19.),
                &th.text_dim(10.).middle().trim().color(tint),
            );
            ui.cv.text(
                &e.body,
                at(114., y + 23., 164., 19.),
                &th.text_dim(11.).middle().trim(),
            );
            let age = (now_unix() - e.at_ms / 1000).max(0);
            let when = match age {
                0..60 => t("Now"),
                60..3600 => format!("{}m", age / 60),
                3600..86400 => format!("{}h", age / 3600),
                _ => format!("{}d", age / 86400),
            };
            ui.cv.text(&when, at(238.,y+4.,41.,19.), &th.text_dim(10.).middle().center().trim());
            if action.clicked && !chats {
                self.manage = Some(Manage::Inbox(vec![e.clone()]));
                return;
            }
            if resp.clicked || action.clicked {
                let entry_id = e.id.clone();
                if chats {
                    self.select_chat(&entry_id, action.clicked);
                    ui.animate();
                    return;
                }
                self.detail = Some(entry_id);
                self.status.clear();
                self.reply.clear()
            }
            if resp.right_clicked {
                pixo_ui::win::set_clipboard_text(&e.body);
            }
        }
    }
}
fn body_view(previous: &mut String, ui: &mut Ui, th: &Theme, r: Rect, s: &str, key: &str) {
    let style = th.text(12.).wrap();
    let height = ui.cv.measure(s, &style, r.w - 10.).h.ceil();
    let sc = id("flow.body");
    if previous != key {
        key.clone_into(previous);
        ui.st.scroll(sc).jump(0.);
    }
    ui.scroll_begin(sc, r);
    ui.cv.text(s, rect(r.x, r.y, r.w - 10., height), &style);
    ui.scroll_end(sc, r, height, &th.accent.into());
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
