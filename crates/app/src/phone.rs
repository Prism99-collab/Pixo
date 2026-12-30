//! Phone transfers use a local, opt-in session. Preview mode never binds a socket.
mod remote;
use crate::transfer::Payload;
use pixo_core::{loc::t, settings::Settings, Wake};
use pixo_kit::{capsule, circle_button, sys, Cmd, Cx, Page, Theme, Tone};
use pixo_tools::{
    grab,
    phone_link::{PhoneEvent, PhoneItem, PhoneLink, PhoneOptions, PhoneSnapshot},
    qr,
};
use pixo_ui::{id, mix, rect, Color, Fit, Image, Rect, Ui};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver},
        Arc,
    },
    time::Instant,
};

pub struct PhonePage {
    link: Option<Arc<PhoneLink>>,
    wake: Wake,
    snapshot: PhoneSnapshot,
    code: Option<(String, Image)>,
    picker: Option<(bool, Receiver<Vec<PathBuf>>)>,
    pending: Vec<Payload>,
    stop_until: f64,
    renew_until: f64,
    closing: Option<(Receiver<()>, bool)>,
    applied: Option<(String, i32)>,
    refresh: Option<Instant>,
    feedback: Option<&'static str>,
    visible: bool,
    offset: usize,
    remote: Option<remote::Remote>,
    composing: bool,
    draft: String,
}
pub(crate) fn draft_id() -> pixo_ui::Id {
    id("phone.draft")
}

impl PhonePage {
    pub fn new(wake: Wake) -> Self {
        Self {
            link: Some(Arc::new(PhoneLink::new(wake.clone(), crate::tray::phone_logo_png()))),
            wake,
            snapshot: Default::default(),
            code: None,
            picker: None,
            pending: vec![],
            stop_until: 0.,
            renew_until: 0.,
            closing: None,
            applied: None,
            refresh: None,
            feedback: None,
            visible: false,
            offset: 0,
            remote: None,
            composing: false,
            draft: String::new(),
        }
    }
    pub fn sample() -> Self {
        let mut p = Self::new(pixo_core::no_wake());
        p.link = None;
        p.snapshot.running = true;
        p.snapshot.qr = qr::encode(b"https://example.invalid/preview", qr::Ecc::Medium);
        p
    }
    fn start(&mut self, s: &mut Settings) {
        let Some(link) = &self.link else { return };
        if self.closing.is_some() || link.is_running() {
            return;
        }
        match link.start(&PhoneOptions::from_settings(s)) {
            Ok(info) => {
                s.phone_port = info.port.into();
                s.phone_token = if s.phone_keep_code {
                    info.token
                } else {
                    String::new()
                };
                s.phone_on = true;
                s.save();
                self.refresh = None;
            }
            Err(_) => self.feedback = Some("Could not start phone transfers"),
        }
    }
    fn close_session(&mut self, cx: &mut Cx, renew: bool) {
        let Some(link) = self.link.clone() else {
            return;
        };
        if self.closing.is_some() {
            return;
        }
        self.renew_until = 0.;
        self.stop_until = 0.;
        self.code = None;
        self.snapshot = Default::default();
        cx.settings.phone_on = renew;
        if renew {
            cx.settings.phone_token.clear();
        }
        cx.cmds.push(Cmd::SettingsChanged);
        let (tx, rx) = mpsc::channel();
        self.closing = Some((rx, renew));
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            link.stop();
            let _ = tx.send(());
            wake();
        });
    }
    fn update(&mut self, s: &mut Settings) {
        if let Some((rx, renew)) = &self.closing {
            if matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                return;
            }
            let restart = *renew;
            self.closing = None;
            if restart {
                self.start(s);
            }
        }
        let Some(link) = &self.link else { return };
        if self.applied.as_ref().is_none_or(|(folder, minutes)| {
            *folder != s.phone_folder || *minutes != s.phone_stop_after
        }) {
            link.apply(&PhoneOptions::from_settings(s));
            self.applied = Some((s.phone_folder.clone(), s.phone_stop_after));
        }
        for e in link.take_events() {
            let msg = match e {
                PhoneEvent::FileArrived {
                    path, auto_open_ok, ..
                } => {
                    if s.phone_open == "folder" || (s.phone_open == "open" && auto_open_ok) {
                        let reveal = s.phone_open == "folder";
                        grab::open_result(&path, reveal);
                    }
                    Some("File received")
                }
                PhoneEvent::TextArrived { text, link, .. } => {
                    if s.phone_copy_text {
                        pixo_ui::win::set_clipboard_text(&text);
                    }
                    if let Some(url) = link.filter(|_| s.phone_open_links) {
                        use windows::{
                            core::{w, HSTRING},
                            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
                        };
                        unsafe {
                            ShellExecuteW(
                                None,
                                w!("open"),
                                &HSTRING::from(url),
                                None,
                                None,
                                SW_SHOWNORMAL,
                            );
                        }
                    }
                    Some("Text received")
                }
                PhoneEvent::FileFailed { .. } => Some("Transfer failed"),
                PhoneEvent::Delivered { .. } => Some("On your phone"),
                PhoneEvent::Stopped { .. } => {
                    self.code = None;
                    None
                }
                PhoneEvent::PhoneSeen { first: true } => Some("Phone connected"),
                _ => None,
            };
            if msg.is_some() && s.phone_notify {
                self.feedback = msg;
            }
        }
        if self.visible {
            self.snapshot = link.snapshot();
        }
    }
    fn focus_draft(ui: &mut Ui, cx: &mut Cx) {
        // Typing needs keyboard focus, but only a native file picker should pin Phone.
        ui.set_focus(draft_id());
        cx.cmds.push(Cmd::HoldOpen(false));
        cx.cmds.push(Cmd::WantKeyboard(true));
    }

    fn compose(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) {
        let th = cx.th;
        let key = draft_id();
        let back = circle_button(ui, th, id("phone.back"), rect(x, y, 28., 28.), "\u{E72B}", 14.);
        ui.tip(&back, rect(x, y, 28., 28.), &t("Back"));
        if cx.current && (back.clicked || ui.take_key(27, false, false)) {
            self.finish_composing(ui, cx);
            return;
        }
        ui.cv.text(&t("To your phone"), rect(x + 34., y, 250., 28.), &th.title(14.).middle().trim());
        if capsule(ui, th, id("phone.clear"), rect(x + 310., y, 86., 28.), &t("Clear"), Tone::Plain).clicked {
            self.draft.clear();
            *ui.edit_state(key) = Default::default();
            Self::focus_draft(ui, cx);
        }
        let body = rect(x, y + 34., 396., 122.);
        // Request focus on interaction only, including clicks in the field padding.
        if cx.current && ui.input.pressed[0] && ui.contains_mouse(body) {
            Self::focus_draft(ui, cx);
        }
        ui.cv.fill_rrect(body, 12., th.ink.a(0.065));
        let hint = t("Text or a link");
        let style = pixo_ui::EditStyle::new(th.text(13.)).multiline(false).placeholder(&hint);
        let edit = ui.edit(key, body.inset(10.), &mut self.draft, &style);
        let too_long = self.draft.len() > pixo_tools::phone_link::MAX_TEXT_BYTES;
        let ready = !too_long && !self.draft.trim().is_empty() && self.closing.is_none();
        ui.cv.text(&t(if too_long { "Text too long" } else { "Ctrl+Enter to send" }),
            rect(x + 3., y + 166., 230., 32.),
            &th.text_dim(11.5).color(if too_long { sys::ORANGE } else { th.dim }).middle().trim());
        ui.push_disabled(!ready);
        let send = capsule(ui, th, id("phone.sendtext"), rect(x + 245., y + 166., 151., 32.), &t("Send to phone"), Tone::Accent);
        ui.pop();
        if cx.current && ready && (send.clicked || edit.submitted) {
            self.start(cx.settings);
            if let Some(link) = self.link.as_ref().filter(|l| l.is_running()) {
                if link.share_text(&self.draft).is_some() {
                    self.snapshot = link.snapshot();
                    self.offset = 0;
                    self.draft.clear();
                    *ui.edit_state(key) = Default::default();
                    self.feedback = Some("Shared with phone");
                    self.finish_composing(ui, cx);
                } else {
                    self.feedback = Some("Could not share text");
                }
            }
            ui.animate();
        }
    }

    fn finish_composing(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.composing = false;
        ui.set_focus(0);
        cx.cmds.push(Cmd::WantKeyboard(false));
        ui.animate();
    }

    fn pick(&mut self, folder: bool) {
        if self.link.is_none() || self.picker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.picker = Some((folder, rx));
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::picker::choose(folder, true).unwrap_or_default());
            wake();
        });
    }
    fn share(&mut self, s: &mut Settings) {
        if self.pending.is_empty() || self.closing.is_some() {
            return;
        }
        self.start(s);
        let Some(link) = &self.link else {
            self.pending.clear();
            return;
        };
        if !link.is_running() {
            self.pending.clear();
            return;
        }
        for drop in self.pending.drain(..) {
            match drop {
                Payload::Files(files) => {
                    if !link.queue_files(files) {
                        self.feedback = Some("Could not share files");
                    }
                }
                Payload::Text(text) => {
                    if link.share_text(&text).is_none() {
                        self.feedback = Some("Could not share text");
                    }
                }
            }
        }
        self.offset = 0;
        self.snapshot = link.snapshot();
    }
}
impl Page for PhonePage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.snapshot.busy { Busy } else if self.code.is_some() { Linked } else { Quiet }
    }

    fn restart_blocked(&self) -> bool {
        !self.pending.is_empty() || self.link.as_ref().is_some_and(|link| link.snapshot().busy)
    }
    fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    fn release_graphics(&mut self) {
        self.code = None;
    }

    fn shown(&mut self, cx: &mut Cx) {
        self.visible = true;
        if cx.settings.phone_on {
            self.start(cx.settings);
        }
        if let Some(link) = &self.link {
            link.set_watching(true);
            link.apply(&PhoneOptions::from_settings(cx.settings));
            self.snapshot = link.snapshot();
        }
        self.refresh = None;
    }
    fn hidden(&mut self) {
        self.visible = false;
        self.remote = None;
        self.composing = false;
        self.renew_until = 0.;
        self.stop_until = 0.;
        if let Some(link) = &self.link {
            link.set_watching(false);
            self.snapshot = Default::default();
        }
    }
    fn background(&mut self, s: &mut Settings) {
        self.update(s);
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, text: Option<String>) {
        if !files.is_empty() {
            self.pending.push(Payload::Files(files));
        } else if let Some(t) = text {
            self.pending.push(Payload::Text(t));
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if self.visible {
            if let Some((folder, rx)) = &self.picker {
                let paths = match rx.try_recv() {
                    Ok(paths) => Some(paths),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.feedback = Some("Could not open file picker");
                        Some(Vec::new())
                    }
                };
                if let Some(paths) = paths {
                    if *folder {
                        if let Some(path) = paths.first() {
                            cx.settings.phone_folder = path.to_string_lossy().into_owned();
                            cx.cmds.push(Cmd::SettingsChanged);
                            if let Some(link) = &self.link {
                                link.apply(&PhoneOptions::from_settings(cx.settings));
                            }
                        }
                    } else if !paths.is_empty() {
                        self.pending.push(Payload::Files(paths));
                    }
                    self.picker = None;
                    cx.cmds.push(Cmd::HoldOpen(false));
                }
            }
            self.share(cx.settings);
            if let Some(link) = self.link.clone().filter(|l| l.is_running()) {
                let left = 10. - self.refresh.map_or(11., |t| t.elapsed().as_secs_f64());
                if left <= 0. {
                    self.refresh = Some(Instant::now());
                    std::thread::spawn(move || link.refresh_address());
                }
                ui.wake_in(if left <= 0. { 10. } else { left });
            }
            if let Some(msg) = self.feedback.take() {
                cx.cmds.push(Cmd::Notice {
                    glyph: "\u{E8EA}".into(),
                    title: t(msg),
                    sub: String::new(),
                });
            }
        }
        let th = cx.th;
        let x = r.x + 22.;
        let y = r.y + 8.;
        if self.composing {
            self.compose(ui, cx, x, y);
            return;
        }
        if let Some(remote) = &mut self.remote {
            if remote.draw(ui, cx, x, y, &self.wake) {
                self.remote = None;
            }
            return;
        }
        // Reserve a full action row below the transfer QR, independent of
        // pairing, the queue and the optional address caption.
        let show_address = cx.settings.phone_show_address && self.snapshot.address.is_some();
        let size = if show_address { 126. } else { 142. };
        let card = rect(x + (150. - size) / 2., y, size, size);
        let on = self.snapshot.running;
        let ready = self.snapshot.qr.is_some();
        let connected = self.snapshot.phone.is_some();
        let rim = if connected { sys::GREEN } else { th.label };
        ui.cv
            .fill_rrect(card.inset(-3.), 16., rim.a(if ready { 0.29 } else { 0.10 }));
        ui.cv
            .fill_rrect(card, 13., if ready { Color::WHITE } else { th.tile_flat });
        if let Some(q) = &self.snapshot.qr {
            let key = self.snapshot.address.as_deref().unwrap_or_default();
            if self.code.as_ref().is_none_or(|(url, _)| url != key) {
                self.code = ui
                    .cv
                    .g
                    .image_from_bytes(&q.to_png(8), 512)
                    .map(|img| (key.into(), img));
            }
            if let Some((_, img)) = &self.code {
                ui.cv
                    .image(img, card.inset(3.), th.radius(16.), 1., Fit::Contain);
            }
        } else {
            let label = if on {
                "Waiting for Wi-Fi"
            } else {
                "Start sharing"
            };
            ui.cv
                .text(&t(label), card, &th.title(13.).center().middle().trim());
        }
        let hit = ui.interact(id("phone.code"), card);
        if ready {
            ui.tip(&hit, card, &t("Click to copy the address"));
        }
        if hit.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        if hit.clicked {
            if !on {
                self.start(cx.settings);
            } else if self
                .snapshot
                .address
                .as_deref()
                .is_some_and(pixo_ui::win::set_clipboard_text)
            {
                self.feedback = Some("Address copied");
                ui.animate();
            }
        }
        let status = match (self.snapshot.queued, self.snapshot.skipped) {
            (0, 0) => self.snapshot.phone.as_deref().filter(|p| !p.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| t(if connected {
                    "Phone connected"
                } else if ready {
                    "Scan for transfers"
                } else if on {
                    "Check your connection"
                } else {
                    "Transfers paused"
                })),
            (n, 0) => format!("{n} queued"),
            (0, n) => format!("{n} skipped"),
            (n, m) => format!("{n} queued · {m} skipped"),
        };
        ui.cv.text(
            &status,
            rect(x, card.bottom() + 4., 150., 18.),
            &th.text(11.).middle().center().trim(),
        );
        if let Some(address) = self.snapshot.address.as_deref().filter(|_| show_address) {
            let a = rect(x, y + 148., 150., 16.);
            ui.cv.text(address, a, &th.text_dim(9.).center().middle().trim());
            let copy = ui.interact(id("phone.address"), a);
            ui.tip(&copy, a, &t("Click to copy the address"));
            if copy.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            if copy.clicked && pixo_ui::win::set_clipboard_text(address) {
                self.feedback = Some("Address copied");
                ui.animate();
            }
        }
        let remote_box = rect(x, y + 167., 150., 31.);
        let (remote, scale) = pixo_kit::draw_capsule(ui, th, id("phone.remote"), remote_box, Tone::Accent);
        let ink = pixo_kit::capsule_ink(th, Tone::Accent);
        ui.push_zoom(scale, remote_box.center());
        ui.cv.text("\u{E7F8}", rect(x + 9., remote_box.y, 20., remote_box.h),
            &th.icon(15.).color(ink).middle().center());
        ui.cv.text(&t("Remote control"), remote_box.inset_xy(30., 0.),
            &th.text(11.5).medium().color(ink).middle().center().trim());
        ui.cv.text("\u{E76C}", rect(x + 123., remote_box.y, 18., remote_box.h),
            &th.icon(10.).color(ink).middle().center());
        ui.pop();
        ui.tip(&remote, remote_box, &t("Control this PC from your phone"));
        if remote.clicked && cx.current && self.link.is_some() {
            self.remote = Some(remote::Remote::open(&self.wake));
            ui.animate();
        }
        let x = x + 168.;
        let folder = PathBuf::from(&cx.settings.phone_folder);
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Downloads");
        let dest = rect(x, y, if on { 108. } else { 137. }, 27.);
        let choose = pixo_kit::capsule_shell(ui, th, id("phone.folder"), dest, Tone::Plain);
        ui.cv.text(
            "\u{E8B7}",
            rect(x + 7., y, 18., 27.),
            &th.icon(13.).middle().center().color(th.label),
        );
        ui.cv.text(
            name,
            rect(x + 31., y, dest.w - 35., 27.),
            &th.text(11.5).middle().trim(),
        );
        ui.tip(&choose, dest, &t("Change receive folder"));
        if choose.clicked {
            self.pick(true);
        }
        if on {
            let a = rect(x + 111., y, 28., 27.);
            let armed = self.renew_until > ui.st.time;
            if armed {
                ui.wake_in(self.renew_until - ui.st.time);
            }
            let rotate = circle_button(
                ui,
                th,
                id("phone.renew"),
                a,
                if armed { "\u{E73E}" } else { "\u{E72C}" },
                13.,
            );
            ui.tip(
                &rotate,
                a,
                &t(if armed {
                    "Click again to replace the link"
                } else {
                    "New QR code"
                }),
            );
            if rotate.clicked {
                if self.snapshot.busy {
                    self.feedback = Some("Wait for transfers to finish");
                } else if armed {
                    self.close_session(cx, true);
                } else {
                    self.renew_until = ui.st.time + 4.;
                    self.stop_until = 0.;
                }
                ui.animate();
            }
        }
        let confirm = self.stop_until > ui.st.time;
        if confirm {
            ui.wake_in(self.stop_until - ui.st.time);
        }
        let action = if self.closing.is_some() {
            "…"
        } else if confirm {
            "Confirm"
        } else if on {
            "Stop"
        } else {
            "Start"
        };
        if capsule(
            ui,
            th,
            id("phone.toggle"),
            rect(x + 144., y, 84., 27.),
            &t(action),
            if on { Tone::Plain } else { Tone::Accent },
        )
        .clicked
        {
            if !on {
                self.start(cx.settings);
            } else if self.snapshot.busy && !confirm {
                self.stop_until = ui.st.time + 3.;
                ui.animate();
            } else {
                self.close_session(cx, false);
            }
        }
        let items = &self.snapshot.items;
        let list = rect(x, y + 32., 228., 128.);
        if items.is_empty() {
            let (title, sub) = match (on, ready, connected) {
                (false, _, _) => ("Start sharing", "Start to create a local link"),
                (_, false, _) => ("Waiting for Wi-Fi", "Connect this PC to your network"),
                (_, _, true) => ("Ready for transfers", "Choose files or send text"),
                _ => ("Pair your phone", "Connect to the same Wi-Fi"),
            };
            for (i, (glyph, heading, hint, color)) in [
                (
                    "\u{E8EA}",
                    title,
                    sub,
                    if connected { sys::GREEN } else { th.label },
                ),
                (
                    "\u{E896}",
                    "To this PC",
                    "Save photos and files here",
                    th.c(sys::TEAL),
                ),
                (
                    "\u{E898}",
                    "To your phone",
                    "Drop files or send text below",
                    th.accent,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let top = list.y + 2. + i as f32 * 42.;
                let icon = rect(x, top + 5., 28., 28.);
                ui.cv.fill_rrect(icon, 9., color.a(0.13));
                ui.cv
                    .text(glyph, icon, &th.icon(14.).center().middle().color(color));
                ui.cv.text(
                    &t(heading),
                    rect(x + 37., top, 191., 19.),
                    &th.text(12.).medium().middle().trim(),
                );
                ui.cv.text(
                    &t(hint),
                    rect(x + 37., top + 18., 191., 18.),
                    &th.text_dim(10.5).middle().trim(),
                );
            }
        } else {
            let w = ui.wheel_over(list);
            if w != 0. {
                self.offset = self
                    .offset
                    .saturating_add_signed(if w < 0. { 1 } else { -1 });
            }
            self.offset = self.offset.min(items.len().saturating_sub(3));
            for (i, item) in items.iter().skip(self.offset).take(3).enumerate() {
                let a = rect(x, list.y + 42. * i as f32, 228., 40.);
                match draw_transfer(ui, th, a, item, on) {
                    Some(RowAction::Copy) => {
                        let ok = pixo_tools::shelf_transfer::copy_to_clipboard(
                            item.path.as_ref().and_then(|p| p.to_str()),
                            item.text.as_deref(),
                        );
                        self.feedback = Some(if ok { "Copied" } else { "Could not copy" });
                        ui.animate();
                    }
                    Some(RowAction::Reveal) => {
                        if let Some(p) = item.path.as_deref() {
                            grab::open_result(p, true);
                        }
                    }
                    Some(RowAction::Remove) => {
                        if let Some(link) = &self.link {
                            link.remove_item(&item.id);
                        }
                    }
                    None => {}
                }
            }
            if items.len() > 3 {
                let h = list.h * 3. / items.len() as f32;
                ui.cv.fill_rrect(
                    rect(x + 230., list.y + h * self.offset as f32 / 3., 2., h),
                    1.,
                    th.dim.a(0.6),
                );
            }
        }
        if capsule(
            ui,
            th,
            id("phone.files"),
            rect(x, y + 169., 68., 29.),
            &t("Files"),
            Tone::Accent,
        )
        .clicked
        {
            self.pick(false);
        }
        if capsule(ui, th, id("phone.text"), rect(x + 72., y + 169., 60., 29.), &t("Text"), Tone::Plain).clicked {
            self.composing = true;
            Self::focus_draft(ui, cx);
            ui.animate();
        }
        if capsule(
            ui,
            th,
            id("phone.paste"),
            rect(x + 136., y + 169., 92., 29.),
            &t("Clipboard"),
            Tone::Plain,
        )
        .clicked
        {
            if let Some(payload) = crate::transfer::clipboard() {
                self.pending.push(payload);
            } else {
                self.feedback = Some("Copy text or files first");
            }
            ui.animate();
        }
        if self.picker.is_some() {
            cx.cmds.push(Cmd::HoldOpen(true));
        }
    }
}

enum RowAction {
    Copy,
    Reveal,
    Remove,
}

fn transfer_status(item: &PhoneItem, on: bool) -> (&'static str, Option<f32>) {
    if item.failed {
        return (
            if item.incoming {
                "Retry on phone"
            } else {
                "Interrupted"
            },
            None,
        );
    }
    if item.sending || !item.done {
        let ratio = (item.size > 0).then(|| item.bytes.min(item.size) as f32 / item.size as f32);
        return (if item.sending { "Sending" } else { "Receiving" }, ratio);
    }
    (
        if item.incoming {
            "Received"
        } else if item.delivered {
            "Sent"
        } else if !on {
            "Paused"
        } else {
            "Shared"
        },
        None,
    )
}

fn draw_transfer(
    ui: &mut Ui,
    th: &Theme,
    a: Rect,
    item: &PhoneItem,
    on: bool,
) -> Option<RowAction> {
    let key = mix(id("phone.item"), id(&item.id));
    let (label, ratio) = transfer_status(item, on);
    let active = !item.failed && (item.sending || !item.done);
    let color = if item.failed {
        sys::ORANGE
    } else if item.incoming {
        th.c(sys::TEAL)
    } else {
        th.label
    };
    let glyph = if item.failed {
        "\u{E7BA}"
    } else if item.incoming {
        "\u{E896}"
    } else {
        "\u{E898}"
    };
    let body = rect(
        a.x,
        a.y,
        if active {
            a.w
        } else if item.done {
            a.w - 56.
        } else {
            a.w - 28.
        },
        a.h,
    );
    let row = pixo_kit::row_button(ui, th, key, body);
    ui.cv.text(
        glyph,
        rect(a.x, a.y, 23., a.h),
        &th.icon(13.).middle().center().color(color),
    );
    let x = a.x + 26.;
    let w = body.w - 28.;
    ui.cv.text(
        &item.name.replace(['\r', '\n'], " "),
        rect(x, a.y, w, 19.),
        &th.text(11.5).medium().middle().trim(),
    );
    let size = grab::size_text(item.size as f64);
    let detail = match ratio {
        Some(f) => format!(
            "{} {:.0}% · {}",
            t(label),
            (f * 100.).floor().min(99.),
            size
        ),
        None => format!("{} · {}", t(label), size),
    };
    ui.cv.text(
        &detail,
        rect(x, a.y + 18., w, 17.),
        &th.text_dim(10.).middle().trim(),
    );
    if let Some(f) = ratio {
        let meter = rect(x, a.y + 36., w, 2.);
        ui.cv.fill_rrect(meter, 1., th.track);
        pixo_kit::motion::transfer(ui, mix(key, 0x781), meter, f, th.c(color));
    }
    if active {
        return None;
    }
    if item.done {
        ui.tip(
            &row,
            body,
            &t(if item.text.is_some() {
                "Copy"
            } else {
                "Show in folder"
            }),
        );
        let b = rect(a.x + a.w - 56., a.y + 6., 27., 27.);
        let copy = circle_button(ui, th, mix(key, 2), b, "\u{E8C8}", 11.);
        ui.tip(&copy, b, &t("Copy"));
        if copy.clicked || row.right_clicked || (row.clicked && item.text.is_some()) {
            return Some(RowAction::Copy);
        }
        if row.clicked {
            return Some(RowAction::Reveal);
        }
    }
    let b = rect(a.x + a.w - 28., a.y + 6., 27., 27.);
    let remove = circle_button(ui, th, mix(key, 1), b, "\u{E711}", 10.);
    ui.tip(
        &remove,
        b,
        &t(if item.incoming {
            "Remove from the list (the file stays)"
        } else {
            "Stop sharing"
        }),
    );
    remove.clicked.then_some(RowAction::Remove)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_button_has_a_separate_full_width_hit_target() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 220, 1.).unwrap();
        let mut page = PhonePage::sample();
        page.snapshot.address = Some("https://example.invalid/preview".into());
        for (show, x, y, target) in [
            (false, 40., 190., "phone.remote"),
            (true, 154., 190., "phone.remote"),
            (true, 97., 163., "phone.address"),
            (false, 97., 100., "phone.code"),
        ] {
            let mut settings = Settings { phone_show_address: show, ..Default::default() };
            let th = Theme::for_key(if show { "neon" } else { "mono" }, 12);
            let mut state = UiState::default();
            let mut input = Input::default();
            input.mouse_in = true;
            input.focused = true;
            input.mouse = pixo_ui::pt(x, y);
            for frame in 0..2 {
                input.pressed[0] = frame == 1;
                input.down[0] = frame == 1;
                let mut cx = Cx { th: &th, settings: &mut settings, cmds: &mut vec![], menu: &mut Default::default(), current: true };
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64);
                page.draw(&mut ui, &mut cx, rect(0., 0., 440., 220.));
                surface.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
            assert_eq!(state.active, id(target), "{target} at {x},{y}");
        }
    }

    #[test]
    fn draft_focus_does_not_pin_or_reclaim_the_notch() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 220, 1.).unwrap();
        let mut page = PhonePage::sample();
        page.composing = true;
        page.draft = "unsent".into();
        let mut state = UiState::default();
        let mut input = Input::default();
        input.focused = true;
        input.mouse_in = true;
        input.mouse = pixo_ui::pt(105., 80.);
        let mut settings = Settings::default();
        let th = Theme::for_key("mono", 12);
        for i in 0..3 {
            input.pressed[0] = i == 0;
            input.down[0] = i == 0;
            input.released[0] = i == 1;
            let mut cmds = Vec::new();
            let mut cx = Cx { th: &th, settings: &mut settings, cmds: &mut cmds, menu: &mut Default::default(), current: true };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, i as f64);
            page.compose(&mut ui, &mut cx, 22., 8.);
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(state.focus, draft_id());
            assert_eq!(cmds.iter().any(|c| matches!(c, Cmd::WantKeyboard(true))), i == 0);
            if i == 0 { assert!(cmds.iter().any(|c| matches!(c, Cmd::HoldOpen(false)))); }
            input.end_frame();
        }
        page.hidden();
        assert!(!page.composing);
        assert_eq!(page.draft, "unsent");
    }

    #[test]
    fn transfer_state_tracks_retries_and_paused_shares() {
        let mut item = PhoneItem {
            incoming: true,
            size: 1000,
            bytes: 250,
            ..Default::default()
        };
        assert_eq!(transfer_status(&item, true), ("Receiving", Some(0.25)));
        item.failed = true;
        assert_eq!(transfer_status(&item, true), ("Retry on phone", None));
        item.incoming = false;
        item.done = true;
        assert_eq!(transfer_status(&item, true), ("Interrupted", None));
        item.failed = false;
        assert_eq!(transfer_status(&item, false), ("Paused", None));
        item.delivered = true;
        item.sending = true;
        item.bytes = 1200;
        assert_eq!(transfer_status(&item, true), ("Sending", Some(1.)));
        item.size = 0;
        assert_eq!(transfer_status(&item, true), ("Sending", None));
    }
}
