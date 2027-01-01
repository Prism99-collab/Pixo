//! Actions affect only Pixo records. Confirmation uses a snapshot, never a live list index.
use super::*;

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;

pub(super) enum Manage {
    Chats,
    HideChats(Vec<(String, i64)>),
    Project,
    Projects,
    Clear(String),
    Delete(Vec<String>),
    Inbox(Vec<Entry>),
}

fn option(ui: &mut Ui, th: &Theme, r: Rect, glyph: &str, title: &str, count: usize) -> bool {
    if count > 0 {
        return hints::link(ui, th, r, glyph, &format!("{} ({count})", t(title)));
    }
    ui.cv.text(
        glyph,
        rect(r.x + 2., r.y, 29., r.h),
        &th.icon(14.).center().middle().color(th.faint),
    );
    ui.cv.text(
        &t(title),
        rect(r.x + 34., r.y, r.w - 60., r.h),
        &th.text_faint(12.).middle().trim(),
    );
    false
}

impl FlowPage {
    pub(super) fn manage_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        ui.set_focus(0);
        cx.cmds.push(Cmd::WantKeyboard(false));
        let Some(sheet) = self.manage.take() else {
            return;
        };
        let row = |n: f32| at(0., 36. + n * 38., 323., 34.);
        if matches!(sheet, Manage::Chats) {
            self.chat_options(ui, cx, r);
            return;
        }
        if matches!(sheet, Manage::Project | Manage::Projects) {
            if circle_button(
                ui,
                th,
                id("flow.manage.back"),
                at(0., 0., 26., 26.),
                "\u{E72B}",
                12.,
            )
            .clicked
            {
                return;
            }
            if let Some(index) = self.project {
                let Some(p) = self.log.projects.get_mut(index) else {
                    return;
                };
                label(
                    ui,
                    th,
                    at(34., 0., 280., 26.),
                    if p.name.is_empty() {
                        "Untitled"
                    } else {
                        &p.name
                    },
                );
                if hints::link(ui, th, row(0.), "\u{ED1A}", "Hide project") {
                    p.hidden = true;
                    self.project = None;
                    self.offset = 0;
                    self.dirty = true;
                    self.flush();
                    return;
                }
                if option(
                    ui,
                    th,
                    row(1.),
                    "\u{E894}",
                    "Clear project items",
                    p.keys.len(),
                ) {
                    self.manage = Some(Manage::Clear(p.id.clone()));
                    return;
                }
                if hints::link(ui, th, row(2.), "\u{E74D}", "Delete project") {
                    self.manage = Some(Manage::Delete(vec![p.id.clone()]));
                    return;
                }
            } else {
                label(ui, th, at(34., 0., 280., 26.), "Manage projects");
                let hidden = self.log.projects.iter().filter(|p| p.hidden).count();
                let visible: Vec<_> = self.log.projects.iter().filter(|p| !p.hidden).collect();
                if option(
                    ui,
                    th,
                    row(0.),
                    "\u{E72C}",
                    "Restore hidden projects",
                    hidden,
                ) {
                    for p in &mut self.log.projects {
                        p.hidden = false;
                    }
                    self.offset = 0;
                    self.dirty = true;
                    self.flush();
                    return;
                }
                let completed = visible.iter().filter(|p| p.stage == 2).count();
                if option(
                    ui,
                    th,
                    row(1.),
                    "\u{E73E}",
                    "Delete completed projects",
                    completed,
                ) {
                    self.manage = Some(Manage::Delete(
                        visible
                            .iter()
                            .filter(|p| p.stage == 2)
                            .map(|p| p.id.clone())
                            .collect(),
                    ));
                    return;
                }
                if option(
                    ui,
                    th,
                    row(2.),
                    "\u{E74D}",
                    "Delete visible projects",
                    visible.len(),
                ) {
                    self.manage = Some(Manage::Delete(
                        visible.iter().map(|p| p.id.clone()).collect(),
                    ));
                    return;
                }
            }
            ui.cv.text(
                &t("Original files stay on your PC."),
                at(4., 154., 315., 26.),
                &th.text_dim(11.).middle(),
            );
            self.manage = Some(sheet);
            return;
        }
        let (title,detail,verb) = match &sheet {
            Manage::Clear(_) => (
                t("Clear project items?"),
                t("Keep the project, note and original files. Only the links to these items are removed."),
                "Clear",
            ),
            Manage::Delete(ids) => (
                format!("Delete {} {}?", ids.len(), t(if ids.len()==1{"project"}else{"projects"})),
                t("Delete these project notes and links from Pixo. Original files and recent work stay on your PC."),
                "Delete",
            ),
            Manage::HideChats(heads) => (
                t(if heads.len() == 1 { "Hide this chat?" } else { "Hide these chats?" }),
                t("They return with the next message. Your notification history and original conversations stay intact."),
                "Hide",
            ),
            Manage::Inbox(entries) => (
                format!("Clear {} {}?", entries.len(), t(if entries.len()==1{"notification"}else{"notifications"})),
                t("Remove these notifications from Pixo only. Messages in your apps stay intact."),
                "Clear",
            ),
            _=>return,
        };
        icon(ui, th, at(0., 5., 32., 30.), "\u{E74D}");
        ui.cv.text(
            &title,
            at(39., 5., 281., 30.),
            &th.title(14.).middle().trim(),
        );
        ui.cv
            .text(&detail, at(6., 47., 308., 80.), &th.text_dim(12.).wrap());
        if button(ui, th, at(0., 146., 156., 32.), "Cancel", Tone::Plain) {
            return;
        }
        if button(ui, th, at(164., 146., 158., 32.), verb, Tone::Accent) {
            ui.st.control_cue = Some(match &sheet {
                Manage::Delete(ids) if ids.len() == 1 => "Eat",
                _ => "Clear",
            });
            if let Manage::HideChats(heads) = sheet {
                if !self.preview {
                    for (key, timestamp) in heads {
                        cx.settings.chats_cleared.insert(key, pixo_notify::notif_history::format_at(timestamp));
                    }
                    cx.cmds.push(Cmd::SettingsChanged);
                    self.refresh(cx.settings);
                    self.offset = 0;
                }
            } else {
                self.apply_management(sheet, cx.settings);
            }
            ui.animate();
        } else {
            self.manage = Some(sheet);
        }
    }

    fn apply_management(&mut self, action: Manage, settings: &Settings) {
        match action {
            Manage::Inbox(entries) => {
                if let Some(history) = &self.history {
                    let selected: std::collections::HashMap<_, _> =
                        entries.iter().map(|e| (e.id.as_str(), e)).collect();
                    history.remove_where(|e| selected.get(e.id.as_str()).copied() == Some(e));
                    self.refresh(settings);
                }
            }
            Manage::Clear(id) => {
                if let Some(i) = self.log.projects.iter().position(|p| p.id == id) {
                    let keys = self.log.projects[i].keys.clone();
                    for key in keys {
                        self.log.exclude(i, &key);
                    }
                    self.dirty = true;
                }
            }
            Manage::Delete(ids) => {
                self.log.projects.retain(|p| !ids.contains(&p.id));
                self.project = None;
                self.dirty = true;
            }
            _ => return,
        }
        self.offset = 0;
        self.flush();
    }
}
