//! PowerShell workspace. The process is started only on the first submitted command.
mod log;
mod session;
use log::{Block, Selection};
use pixo_core::{loc::t, settings::Settings, Wake};
use pixo_kit::{fill_shape, stroke_shape, Cmd, Cx, Page, Theme};
use pixo_ui::{id, pt, rect, Cursor, EditStyle, Font, Rect, TextStyle, Ui};
use session::Session;
use std::{
    collections::VecDeque,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

pub struct TerminalPage {
    wake: Wake,
    session: Option<Session>,
    shell: &'static str,
    blocks: VecDeque<Block>,
    pending: bool,
    serial: u64,
    input: String,
    draft: String,
    hist: Option<usize>,
    end: bool,
    selection: Option<Selection>,
    demo: bool,
    folder: String,
    active: bool,
}
fn remember(hist: &mut Vec<String>, command: &str) {
    let lower = command.to_ascii_lowercase();
    if [
        "password", "passwd", "token", "secret", "api_key", "api-key", "apikey", "bearer",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return;
    }
    hist.retain(|v| v != command);
    hist.push(command.into());
    hist.drain(..hist.len().saturating_sub(50));
}
fn folder(settings: &Settings) -> String {
    if !settings.terminal_folder.is_empty() && Path::new(&settings.terminal_folder).is_dir() {
        settings.terminal_folder.clone()
    } else {
        std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())
    }
}
fn compact(path: &str) -> String {
    if let Ok(home) = std::env::var("USERPROFILE") {
        if path
            .get(..home.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(&home))
        {
            let tail = &path[home.len()..];
            if tail.is_empty() || tail.starts_with('\\') {
                return format!("~{tail}");
            }
        }
    }
    path.into()
}
impl TerminalPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            session: None,
            shell: "PowerShell",
            blocks: VecDeque::new(),
            pending: false,
            serial: 0,
            input: String::new(),
            draft: String::new(),
            hist: None,
            end: true,
            selection: None,
            demo: false,
            folder: String::new(),
            active: false,
        }
    }
    pub fn sample() -> Self {
        let mut page = Self::new(pixo_core::no_wake());
        page.demo = true;
        page.shell = "PowerShell 7";
        page.folder = r"~\Projects\Pixo".into();
        for (cmd, code, seconds, lines) in [
            (
                "git status",
                0,
                0.21,
                vec![
                    ("On branch main", false),
                    ("nothing to commit, working tree clean", false),
                ],
            ),
            (
                "npm run build",
                1,
                4.8,
                vec![
                    ("> vite build", false),
                    ("error TS2304: Cannot find name 'Pager'.", true),
                    ("src/app.ts:42:7", true),
                ],
            ),
            (
                "Get-Date",
                0,
                0.03,
                vec![("Friday, 27 November 2026 23:58:12", false)],
            ),
        ] {
            page.serial += 1;
            let mut b = Block::new(page.serial, cmd);
            for (line, error) in lines {
                b.push(line.into(), error);
            }
            b.done = Some((code, code != 0, seconds));
            page.blocks.push_back(b);
        }
        page
    }
    fn clear(&mut self) {
        self.blocks.clear();
        self.selection = None;
        self.end = true;
    }
    fn stop(&mut self) {
        if !self.pending {
            return;
        }
        self.session = None;
        if let Some(b) = self.blocks.back_mut() {
            b.push(t("Stopped"), true);
            b.done = Some((-1, true, b.start.elapsed().as_secs_f64()));
        }
        self.pending = false;
    }
    fn run(&mut self, s: &mut Settings, cmd: &str) {
        let cmd = cmd.trim();
        if cmd.is_empty() || self.demo {
            return;
        }
        if matches!(cmd, "clear" | "cls") {
            self.clear();
            return;
        }
        if self.pending {
            return;
        }
        self.hist = None;
        remember(&mut s.terminal_history, cmd);
        s.save();
        self.serial += 1;
        self.blocks.push_back(Block::new(self.serial, cmd));
        if self.blocks.len() > 40 {
            self.blocks.pop_front();
        }
        self.selection = None;
        self.end = true;
        self.pending = true;
        self.session
            .get_or_insert_with(|| Session::new(self.folder.clone(), self.wake.clone()))
            .run(cmd.into());
    }
    fn drain(&mut self, s: &mut Settings) {
        let Some(session) = &self.session else { return };
        let batch = session.take();
        if let Some(name) = batch.shell {
            self.shell = name;
        }
        if batch.dead {
            self.session = None;
        }
        if !self.pending {
            return;
        }
        if let Some(b) = self.blocks.back_mut() {
            b.lost += batch.lost;
            for (text, err) in batch.output {
                b.push(text, err);
            }
        }
        if let Some(done) = batch.done.or_else(|| {
            batch.dead.then(|| session::Done {
                code: -1,
                failed: true,
                folder: String::new(),
            })
        }) {
            self.pending = false;
            if let Some(b) = self.blocks.back_mut() {
                b.finish(done.code, done.failed);
            }
            if !done.folder.is_empty() {
                self.folder = done.folder;
            }
            if self.folder != s.terminal_folder {
                s.terminal_folder.clone_from(&self.folder);
                s.save();
            }
            (self.wake)();
        }
    }
    fn typing(&mut self, cx: &mut Cx, on: bool) {
        if on != self.active {
            self.active = on;
            cx.cmds.push(Cmd::WantKeyboard(on));
            cx.cmds.push(Cmd::HoldOpen(on));
        }
    }
    fn history(&mut self, hist: &[String], up: bool) {
        if up && !hist.is_empty() {
            if self.hist.is_none() {
                self.draft.clone_from(&self.input);
            }
            self.hist = Some(
                self.hist
                    .unwrap_or(hist.len())
                    .min(hist.len())
                    .saturating_sub(1),
            );
        } else if let Some(i) = self.hist {
            self.hist = (i + 1 < hist.len()).then_some(i + 1);
        } else {
            return;
        }
        self.input
            .clone_from(self.hist.and_then(|i| hist.get(i)).unwrap_or(&self.draft));
    }
    fn prompt(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let input = id("terminal.input");
        if self.active && ui.take_key_any(27).is_some() {
            self.selection = None;
            ui.set_focus(0);
            self.typing(cx, false);
        }
        if self.active && ui.take_key(76, true, false) {
            self.clear();
        }
        if self.active && ui.st.focus == input {
            let up = ui.take_key_any(38).is_some();
            if up || ui.take_key_any(40).is_some() {
                self.history(&cx.settings.terminal_history, up);
                ui.edit_state(input).to_end(&self.input);
            }
            if self.pending && !ui.edit_state(input).has_selection() && ui.take_key(67, true, false)
            {
                self.stop();
            }
        }
        fill_shape(ui, th, r, th.radius(9.), th.ink.a(0.05));
        stroke_shape(
            ui,
            th,
            r.inset(0.5),
            th.radius(9.),
            if ui.st.focus == input {
                th.accent.a(0.7)
            } else {
                th.line
            },
            1.,
        );
        pixo_kit::signal_marks(ui, th, r, if ui.st.focus == input { 1. } else { 0.48 });
        ui.cv.text(
            ">",
            rect(r.x + 10., r.y, 14., r.h),
            &mono(th, 13.).color(th.accent).semibold().middle(),
        );
        let hint = if self.input.is_empty() {
            if cx.settings.terminal_history.is_empty() {
                String::new()
            } else {
                format!("↑ {}", t("history"))
            }
        } else {
            "Enter".into()
        };
        ui.cv.text(
            &hint,
            rect(r.right() - 75., r.y, 65., r.h),
            &th.text_dim(10.).right().middle().trim(),
        );
        let edit = rect(r.x + 24., r.y, r.w - 102., r.h);
        let placeholder = t("Type a command");
        let mut style = EditStyle::new(mono(th, 12.)).placeholder(&placeholder);
        style.placeholder_color = th.dim;
        style.selection = th.accent.a(0.35);
        if let Some(choice) = cx.menu.picked(input) {
            if let Some(&vk) = [88, 67, 86, 65].get(choice) {
                ui.set_focus(input);
                ui.input.keys.push(pixo_ui::KeyPress {
                    vk,
                    ctrl: true,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
        }
        let resp = ui.edit(input, edit, &mut self.input, &style);
        if resp.menu {
            let selected = ui.edit_state(input).has_selection();
            let items = ["Cut", "Copy", "Paste", "Select all"]
                .iter()
                .enumerate()
                .map(|(i, label)| pixo_kit::MenuItem::new(&t(label)).disabled(i < 2 && !selected))
                .collect();
            cx.menu.open(ui, input, edit, items);
        }
        if cx.current && (resp.gained_focus || ui.st.focus == input) {
            self.selection = None;
            self.typing(cx, true);
        }
        if cx.current
            && resp.submitted
            && (!self.pending || matches!(self.input.trim(), "cls" | "clear"))
        {
            let cmd = std::mem::take(&mut self.input);
            ui.edit_state(input).to_end("");
            self.run(cx.settings, &cmd);
            ui.animate();
        }
    }
    fn head(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let name = if th.is_neon() {
            self.shell.to_uppercase()
        } else {
            self.shell.into()
        };
        let style = th.title(if th.is_neon() { 10. } else { 11.5 }).middle();
        let w = ui.cv.text(&name, r, &style).w;
        let area = rect(
            r.x + w + 8.,
            r.y,
            r.w - w - if self.pending { 100. } else { 72. },
            r.h,
        );
        let link = ui.interact(id("terminal.folder"), area);
        if link.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.tip(
            &link,
            area,
            &format!("{}\n{}", t("Open this folder"), self.folder),
        );
        ui.cv.text(
            &compact(&self.folder),
            area,
            &mono(th, 10.5)
                .middle()
                .color(if link.hovered { th.accent } else { th.dim })
                .trim(),
        );
        if link.clicked && !self.demo {
            let _ = Command::new("explorer.exe").arg(&self.folder).spawn();
        }
        for (i, (glyph, tip)) in [
            ("\u{E8A7}", "Open in Windows Terminal"),
            ("\u{E894}", "Clear (Ctrl+L)"),
            ("\u{E71A}", "Stop (Ctrl+C)"),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 2 && !self.pending {
                continue;
            }
            let cell = rect(r.right() - 28. * (i + 1) as f32, r.y, 27., 26.);
            let resp = pixo_kit::row_button(ui, th, id(tip), cell);
            let lift = ui.feedback(pixo_ui::mix(id(tip), 8), &resp, 0.8);
            let shift = if i == 0 && !ui.st.reduce_motion { lift * 1.6 } else { 0. };
            ui.cv.text(
                glyph,
                cell.offset(shift, -shift),
                &TextStyle::icon(12., th.dim.mix(th.ink, lift)),
            );
            ui.tip(&resp, cell, &t(tip));
            if resp.clicked && !self.demo {
                pixo_sound::play("Tap");
                match i {
                    0 => {
                        let opened = Command::new("wt.exe")
                            .arg("-d")
                            .arg(PathBuf::from(&self.folder).join("."))
                            .spawn()
                            .or_else(|_| {
                                Command::new("powershell.exe")
                                    .current_dir(&self.folder)
                                    .creation_flags(0x10)
                                    .spawn()
                            });
                        match opened {
                            Ok(_) => cx.cmds.push(Cmd::Close),
                            Err(e) => cx.cmds.push(Cmd::Notice {
                                glyph: glyph.into(),
                                title: t(tip),
                                sub: e.to_string(),
                            }),
                        }
                    }
                    1 => self.clear(),
                    _ => self.stop(),
                }
            }
        }
    }
    fn empty(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let lead = if cx.settings.notch_face && r.w >= 320. {
            pixo_kit::companion::illustration(ui, cx, rect(r.x, r.y + 13., 54., 30.), "\u{E756}");
            62.
        } else { 2. };
        ui.cv.text(
            &t("Run a command"),
            rect(r.x + lead, r.y + 7., r.w - lead - 2., 20.),
            &th.title(14.).middle(),
        );
        ui.cv.text(
            &t("Your folder and variables carry over from one command to the next"),
            rect(r.x + lead, r.y + 30., r.w - lead - 2., 30.),
            &th.text_dim(11.).wrap().max_lines(2).line_height(14.).trim(),
        );
        let mut picks: Vec<&String> = Vec::new();
        for cmd in cx.settings.terminal_history.iter().rev() {
            if !picks.contains(&cmd) {
                picks.push(cmd);
            }
            if picks.len() == 4 {
                break;
            }
        }
        let mut picks: Vec<&str> = picks.into_iter().map(String::as_str).collect();
        if picks.is_empty() {
            picks = vec!["git status", "Get-ChildItem", "ipconfig", "Get-Date"];
        }
        let width = if picks.len() == 1 {
            r.w
        } else {
            (r.w - 6.) / 2.
        };
        let mut run = None;
        for (i, cmd) in picks.iter().enumerate() {
            let cell = rect(
                r.x + (i % 2) as f32 * (width + 6.),
                r.y + 64. + (i / 2) as f32 * 37.,
                width,
                31.,
            );
            fill_shape(ui, th, cell, th.radius(7.), th.ink.a(0.055));
            stroke_shape(ui, th, cell.inset(0.5), th.radius(7.), th.line, 1.);
            let resp = pixo_kit::row_button(ui, th, id(cmd), cell);
            ui.tip(&resp, cell, cmd);
            ui.cv.text(
                "\u{E756}",
                rect(cell.x + 9., cell.y, 14., cell.h),
                &TextStyle::icon(10., th.accent),
            );
            ui.cv.text(
                cmd,
                cell.margin(29., 0., 7., 0.),
                &mono(th, 11.5).middle().trim(),
            );
            if resp.clicked {
                run = Some(cmd.to_string());
            }
        }
        if let Some(cmd) = run {
            self.run(cx.settings, &cmd);
            ui.animate();
        }
    }
}
fn mono(th: &Theme, size: f32) -> TextStyle {
    th.text(size).font(Font::MONO)
}
impl Page for TerminalPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.pending { Busy } else { Quiet }
    }

    fn restart_blocked(&self) -> bool {
        self.pending && self.session.as_ref().is_some_and(Session::busy)
    }
    fn background(&mut self, s: &mut Settings) {
        self.drain(s);
    }
    fn hidden(&mut self) {
        // Collapse bypasses the outgoing page animation. The next click must
        // request keyboard ownership again without losing the draft or job.
        self.active = false;
        self.selection = None;
    }
    fn shown(&mut self, cx: &mut Cx) {
        self.end = true;
        if self.folder.is_empty() {
            self.folder = folder(cx.settings);
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if !cx.current && self.active {
            if ui.st.focus == id("terminal.input") {
                ui.set_focus(0);
            }
            self.selection = None;
            self.typing(cx, false);
        }
        self.drain(cx.settings);
        let body = r.margin(21., if cx.th.is_neon() { 2. } else { 4. }, 21., 6.);
        self.head(ui, cx, rect(body.x, body.y, body.w, 26.));
        self.prompt(ui, cx, rect(body.x, body.bottom() - 34., body.w, 34.));
        let log = body.margin(0., 29., 0., 37.);
        if self.blocks.is_empty() {
            self.empty(ui, cx, log);
        } else {
            self.draw_log(ui, cx, log);
        }
        if self.pending {
            ui.wake_in(0.06);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_secret_history() {
        let mut history = vec![];
        for cmd in [
            "Password", "APi_Key", "Bearer", "a token", "secret", "passwd", "api-key",
        ] {
            remember(&mut history, cmd);
        }
        assert!(history.is_empty());
        for i in 0..80 {
            remember(&mut history, &i.to_string());
        }
        remember(&mut history, "55");
        assert_eq!(history.len(), 50);
        assert_eq!(history.last().unwrap(), "55");
    }
    #[test]
    fn collapse_releases_keyboard_but_keeps_draft_and_job() {
        let mut p = TerminalPage::sample();
        p.pending = true;
        p.input = "draft".into();
        p.active = true;
        p.hidden();
        assert!(!p.active);
        assert!(p.pending);
        assert_eq!(p.input, "draft");
    }
    #[test]
    fn restores_draft() {
        let mut p = TerminalPage::sample();
        p.input = "work".into();
        let h = ["first".into(), "last".into()];
        p.history(&h, true);
        assert_eq!(p.input, "last");
        p.history(&h, true);
        assert_eq!(p.input, "first");
        p.history(&h, false);
        p.history(&h, false);
        assert_eq!(p.input, "work");
    }
}
