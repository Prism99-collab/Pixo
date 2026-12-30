//! Calls shares the shell's call detector. Audio tests only run while explicitly requested.
mod actions;
mod chat;
mod discord;
mod visual;
use pixo_audio::{Audio, MicCheck, Phase, Snapshot, VoiceGate};
use pixo_core::{loc::t, settings::Settings, store, time, Wake};
use pixo_kit::{
    accent_fill, capsule, field, fill_shape, segment, slider, Cmd, Cx, Page, SliderLook, Tone,
};
use pixo_media::Media;
use pixo_notify::{
    calls::{self, Act},
    notify::Notifications,
    shell,
};
use pixo_power::focus::FocusService;
use pixo_search::launcher::{Entry, Kind, LauncherIndex};
use pixo_ui::{id, mix, rect, Rect, Ui};
use std::sync::{mpsc::Receiver, Arc};
use visual::{button, controls, icon};

struct Services {
    wake: Wake,
    audio: Arc<Audio>,
    focus: Arc<FocusService>,
    notify: Option<Arc<Notifications>>,
    media: Media,
}
#[derive(Default, PartialEq)]
enum Sheet {
    #[default]
    Main,
    Audio,
    Chat,
    Discord,
    Recent,
}
#[derive(Default)]
struct Effects {
    focus: bool,
    icons: bool,
    presenter: bool,
    player: Option<u32>,
    quiet: bool,
    quiet_level: Option<i32>,
    auto_quiet: bool,
    deaf: Option<(bool, bool)>,
}
type Record = (String, String, i64, u64);
const HISTORY: &str = "calls-rust.json";
#[derive(Default)]
pub struct CallsPage {
    svc: Option<Arc<Services>>,
    next: u64,
    sheet: Sheet,
    offset: usize,
    input: bool,
    check: Option<MicCheck>,
    live: bool,
    note: String,
    fix: Option<f32>,
    until: u64,
    active: Option<LiveCall>,
    ring: Option<(String, String)>,
    fx: Effects,
    press: Option<f64>,
    ptt: bool,
    end: Option<f64>,
    message: String,
    chat: chat::Chat,
    discord: discord::Panel,
    reset_editor: bool,
    job: Option<Receiver<&'static str>>,
    history: Option<Vec<Record>>,
    history_load: Option<Receiver<Vec<Record>>>,
    recent_ends: Vec<Record>,
    history_saves: store::SaveQueue,
    apps: Vec<Entry>,
    index: Arc<std::sync::OnceLock<LauncherIndex>>,
    app_source: std::sync::Weak<Vec<Entry>>,
    icons: pixo_page_clipboard::icons::Cache,
    visible: bool,
    gate: Option<VoiceGate>,
    last: f64,
    spoken: u64,
    total: u64,
}
fn legacy_records(rows: &[serde_json::Value]) -> Vec<Record> {
    rows.iter()
        .filter_map(|r| {
            let name = r.get("Name")?.as_str()?;
            let app = r
                .get("Key")
                .and_then(|v| v.as_str())
                .map(program)
                .unwrap_or(name);
            let label = r
                .get("With")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .unwrap_or(name);
            Some((
                app.into(),
                label.into(),
                time::parse_iso(r.get("Start")?.as_str()?)?,
                r.get("Seconds")?.as_u64()?,
            ))
        })
        .take(30)
        .collect()
}

fn program(key: &str) -> &str {
    let name = key.rsplit(['\\', '/']).next().unwrap_or(key);
    match name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") => stem,
        _ => name,
    }
}
fn is_discord(key:&str)->bool {
    matches!(program(key).to_ascii_lowercase().as_str(), "discord"|"discordptb"|"discordcanary")
}

type LiveCall = (String, String, u64);

fn changed_call(previous: Option<&LiveCall>, current: Option<&LiveCall>) -> bool {
    match (previous, current) {
        (Some((old_key, _, old_at)), Some((key, _, at))) => old_at != at || old_key != key,
        (None, None) => false,
        _ => true,
    }
}
fn elapsed(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}
fn scroll_page(offset: usize, slots: usize, count: usize, wheel: f32) -> usize {
    if wheel > 0. {
        offset.saturating_sub(slots)
    } else {
        (offset + slots).min(count.saturating_sub(1) / slots * slots)
    }
}
#[test]
fn wheel_stops_at_first_and_last_partial_call_pages() {
    assert_eq!(scroll_page(0, 4, 9, 1.), 0);
    assert_eq!(scroll_page(4, 4, 9, -1.), 8);
    assert_eq!(scroll_page(8, 4, 9, -1.), 8);
    assert_eq!(scroll_page(8, 4, 9, 1.), 4);
}
fn tone(on: bool) -> Tone {
    if on {
        Tone::Selected
    } else {
        Tone::Plain
    }
}
fn match_app(key: &str, a: &pixo_audio::App) -> bool {
    a.path
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(key))
        || a.key.eq_ignore_ascii_case(key)
        || a.name.eq_ignore_ascii_case(key)
}
impl CallsPage {
    pub fn new(
        wake: Wake,
        audio: Arc<Audio>,
        focus: Arc<FocusService>,
        notify: Option<Arc<Notifications>>,
        media: Media,
        index: Arc<std::sync::OnceLock<LauncherIndex>>,
    ) -> Self {
        let mut page = Self::default();
        page.index = index;
        page.svc = Some(Arc::new(Services {
            wake,
            audio,
            focus,
            notify,
            media,
        }));
        page
    }
    pub fn sample() -> Self {
        Self::default()
    }
    fn note(&mut self, s: &str) {
        self.fix = None;
        self.note = t(s);
        self.until = time::tick_ms() + 4000;
    }
    fn stop(&mut self) {
        if let Some(c) = self.check.take() {
            c.stop()
        }
    }
    fn release(&mut self) {
        self.press = None;
        self.end = None;
        if self.ptt {
            if let Some(s) = &self.svc {
                s.audio.set_mic_muted(true)
            }
            self.ptt = false
        }
    }
    fn restore(&mut self) {
        self.release();
        if let Some(s) = &self.svc {
            self.fx.restore(s)
        }
        self.fx = Effects::default();
    }
    fn read_history() -> Vec<Record> {
        store::load(HISTORY).unwrap_or_else(|| {
            let rows: Vec<serde_json::Value> = store::load("calls.json").unwrap_or_default();
            legacy_records(&rows)
        })
    }
    fn load(&mut self) {
        if self.history.is_some() || self.history_load.is_some() { return; }
        let Some(v) = self.svc.as_ref() else { return };
        let wake = v.wake.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("calls-load".into()).spawn(move || {
            if tx.send(Self::read_history()).is_ok() { wake(); }
        }).is_ok() {
            self.history_load = Some(rx);
        } else {
            self.history = Some(Self::read_history());
        }
    }
    fn receive_history(&mut self, closing: bool) {
        let Some(rx) = &self.history_load else { return };
        let saved = if closing {
            rx.recv().ok()
        } else {
            match rx.try_recv() {
                Ok(rows) => Some(rows),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => None,
            }
        };
        self.history_load = None;
        // Never overwrite unread history with just the incoming call.
        self.history = Some(saved.unwrap_or_else(Self::read_history));
        self.merge_recent();
    }
    fn merge_recent(&mut self) {
        if self.recent_ends.is_empty() { return; }
        if let Some(h) = &mut self.history {
            h.splice(..0, self.recent_ends.drain(..).rev());
            h.truncate(30);
            if self.svc.is_some() { self.history_saves.save(HISTORY, h.clone()); }
        }
    }
    fn poll(&mut self, s: &Settings) {
        let Some(v) = self.svc.clone() else { return };
        let now = time::tick_ms();
        if now < self.next {
            return;
        }
        self.next = now + 950;
        let Some(n) = &v.notify else { return };
        let snap = v.audio.snapshot();
        let (active, ring) = n.calls(|c, at| {
            c.on_capture(at, &snap.recording, &|key| {
                snap.playing.iter().any(|p| p.eq_ignore_ascii_case(key))
            });
            c.ring_tick(at, None);
            (
                c.call().map(|a| {
                    (
                        a.key.clone(),
                        a.name.clone().unwrap_or_else(|| program(&a.key).into()),
                        a.started_ms,
                    )
                }),
                c.ring().map(|(a, b)| (a.to_owned(), b.to_owned())),
            )
        });
        if self.visible && (self.ring != ring || self.active != active) {
            (v.wake)();
        }
        self.ring = ring;
        // A resolved display name is the same call. A new call in the same app
        // must not inherit hold-to-talk, a pending hang-up, or the last draft.
        if changed_call(self.active.as_ref(), active.as_ref()) {
            self.stop();
            self.restore();
            // Microphone capture can stop while Discord is muted or start
            // after the user opens Room. Keep the pinned text chat independent
            // of those edges. A different calling app must still reset it.
            let keep_room = self.sheet==Sheet::Discord && active.as_ref().is_none_or(|a|is_discord(&a.0));
            self.offset = 0;
            if !keep_room {
                self.sheet = Sheet::Main;
                self.message.clear();
                self.chat = Default::default();
                self.discord = Default::default();
                self.job = None;
                self.reset_editor = true;
            }
            self.gate = None;
            self.total = 0;
            self.spoken = 0;
            if let Some((key, name, start)) = self.active.take() {
                // The detector keeps the start timestamp when the session
                // switches processes. Log only an actual end, never that switch.
                if s.call_history
                    && active.as_ref().is_none_or(|a| a.2 != start)
                    && now.saturating_sub(start) >= 10_000
                {
                    let len = now.saturating_sub(start) / 1000;
                    self.load();
                    self.recent_ends.push((
                        program(&key).into(), name, time::now_unix() - len as i64, len,
                    ));
                    self.merge_recent();
                }
            }
            if let Some((key, _, _)) = &active {
                if s.call_focus && !v.focus.is_on() {
                    v.focus.set(true);
                    self.fx.focus = true;
                }
                if s.call_pause_music {
                    let m = v.media.snapshot();
                    if m.playing
                        && !m.exe.eq_ignore_ascii_case(program(key))
                        && m.current.is_some()
                        && v.media.set_playing(false)
                    {
                        self.fx.player = m.current
                    }
                }
                self.fx.auto_quiet = s.call_quiet_others;
                self.fx.quiet = s.call_quiet_others;
            }
        }
        self.active = active;
        if let Some((key, _, _)) = &self.active {
            // A manual toggle lasts until the call ends or the preference changes.
            if self.fx.auto_quiet != s.call_quiet_others {
                self.fx.auto_quiet = s.call_quiet_others;
                if s.call_quiet_others {
                    self.fx.quiet = true;
                } else {
                    self.fx.unquiet(&v.audio);
                }
            }
            if self.fx.quiet {
                self.fx.duck(&v.audio, key, s.call_quiet_level)
            }
        }
    }
    fn list_apps(&mut self) {
        let Some(i) = self.index.get() else { return };
        let entries = i.entries();
        // The launcher publishes partial lists while indexing, including empty
        // ones. Rescan once per new snapshot without retaining the old list.
        if self.app_source.as_ptr() == Arc::as_ptr(&entries) { return; }
        self.app_source = Arc::downgrade(&entries);
        self.apps.clear();
        for name in [
            "Discord",
            "Microsoft Teams",
            "Teams",
            "Zoom",
            "Zoom Workplace",
            "WhatsApp",
            "Telegram",
            "Slack",
            "Signal",
            "Skype",
        ] {
            if let Some(e) = entries
                .iter()
                .find(|e| e.kind == Kind::App && e.name.eq_ignore_ascii_case(name))
            {
                let mut e = e.clone();
                e.name = name.replace("Microsoft ", "").replace(" Workplace", "");
                if !self.apps.iter().any(|a| a.name == e.name) {
                    self.apps.push(e)
                }
            }
        }
    }
}
impl Effects {
    fn duck(&mut self, a: &Audio, key: &str, level: i32) {
        if self.quiet_level != Some(level) {
            a.quiet_others(Some((key, level)));
            self.quiet_level = Some(level);
        }
    }
    fn unquiet(&mut self, a: &Audio) {
        if self.quiet_level.take().is_some() {
            a.quiet_others(None);
        }
        self.quiet = false;
    }
    fn undeafen(&mut self, a: &Audio) {
        if let Some((mic, out)) = self.deaf.take() {
            let snap = a.snapshot();
            if snap.muted {
                a.set_muted(out)
            }
            if snap.mic_muted {
                a.set_mic_muted(mic)
            }
        }
    }
    fn restore(&mut self, s: &Services) {
        self.undeafen(&s.audio);
        self.unquiet(&s.audio);
        if self.focus {
            s.focus.set(false)
        }
        if self.icons && shell::desktop_icons_shown() == Some(false) {
            shell::toggle_desktop_icons();
        }
        if let Some(id) = self.player {
            let m = s.media.snapshot();
            if m.current == Some(id) && !m.playing {
                s.media.set_playing(true);
            }
        }
    }
}
impl Drop for CallsPage {
    fn drop(&mut self) {
        self.stop();
        self.restore();
        if !self.recent_ends.is_empty() { self.receive_history(true); }
    }
}
impl Page for CallsPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.active.is_some() { Linked } else { Quiet }
    }

    fn shown(&mut self, cx: &mut Cx) {
        self.visible = true;
        // Validate the call before displaying a previously typed reply.
        self.next = 0;
        self.poll(cx.settings);
        if let Some(v) = &self.svc {
            self.index.get_or_init(|| LauncherIndex::new(v.wake.clone())).refresh(false);
            self.list_apps();
            if cx.settings.call_history {
                self.load();
            }
        }
    }
    fn release_graphics(&mut self) {
        self.discord.release_graphics();
        self.icons = Default::default();
    }
    fn hidden(&mut self) {
        self.visible = false;
        self.discord.pause();
        self.chat.confirm = None;
        self.release_graphics();
        self.stop();
        self.release();
        // Keep the current sheet until the call identity changes in poll().
    }
    fn background(&mut self, s: &mut Settings) {
        self.receive_history(false);
        self.poll(s)
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.receive_history(false);
        // A new call must not inherit undo history or the old keyboard grab.
        if cx.current && std::mem::take(&mut self.reset_editor) {
            let message = id("calls.message");
            *ui.edit_state(message) = Default::default();
            if ui.has_focus(message) {
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
            }
        }
        // Keep elapsed time and detection transitions current even if no audio meter is active.
        if cx.current && self.svc.is_some() {
            ui.wake_in(1.);
        }
        let x = r.x + 18.;
        let y = r.y + 6.;
        let th = cx.th;
        if let Some(result) = self.job.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) if self.discord.timed_out() => {
                Some("Timed out · check Discord before retrying")
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some("Action unavailable"),
        }) {
            self.job = None;
            self.discord.finish_job();
            let had_text = !self.message.is_empty();
            let result = self.chat.complete(result, &mut self.message);
            if had_text && self.message.is_empty() {
                *ui.edit_state(id("calls.message")) = Default::default();
            }
            if result == "Back to call" && self.visible && cx.current && self.sheet == Sheet::Main {
                cx.cmds.push(Cmd::Close);
            } else {
                self.note(result);
            }
        }
        if self.job.is_some() {
            ui.wake_in(0.25)
        }
        let snap = self
            .svc
            .as_ref()
            .map(|v| v.audio.snapshot())
            .unwrap_or_default();
        if self.sheet == Sheet::Main && self.active.is_some() {
            self.in_call(ui, cx, x, y, &snap);
            return;
        }
        let title = match self.sheet {
            Sheet::Audio => t("Audio devices"),
            Sheet::Chat => t("Chat"),
            Sheet::Discord => t("Discord"),
            Sheet::Recent => t("Recent calls"),
            Sheet::Main if self.ring.is_some() => t("Incoming call"),
            Sheet::Main => self
                .active
                .as_ref()
                .map(|a| a.1.clone())
                .unwrap_or_else(|| {
                    t(if snap.mic_muted {
                        "Mic muted"
                    } else if snap.has_mic || self.svc.is_none() {
                        "Ready to call"
                    } else {
                        "No microphone"
                    })
                }),
        };
        let symbol = match self.sheet {
            Sheet::Audio => "\u{E7F6}",
            Sheet::Chat | Sheet::Discord => "\u{E8BD}",
            Sheet::Recent => "\u{E81C}",
            Sheet::Main => "\u{E717}",
        };
        let first = rect(x, y + 1., 24., 24.);
        icon(ui, th, first, symbol, 16., true);
        ui.cv.text(
            &title,
            rect(x + 30., y, if self.sheet == Sheet::Main && self.ring.is_none() { 88. } else { 180. }, 26.),
            &th.title(15.).middle().trim(),
        );
        if self.sheet != Sheet::Main {
            if self.sheet == Sheet::Recent {
                self.list_apps();
            }
            if button(
                ui,
                th,
                id("calls.back"),
                rect(x + 332., y, 72., 26.),
                "\u{E72B}",
                &t("Back"),
                false,
            )
            .clicked
                || ui.take_key(pixo_ui::vk::ESCAPE, false, false)
            {
                if self.sheet == Sheet::Discord && self.discord.close_reader() {
                    ui.wake_in(0.);
                    return;
                }
                self.sheet = Sheet::Main;
                self.discord.pause();
                self.chat.confirm = None;
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
                return;
            }
            self.sheet_body(ui, cx, x, y + 35., &snap);
            return;
        }
        if self.ring.is_none() && button(ui, th, id("calls.discord"), rect(x+120.,y,95.,26.), "\u{E8BD}", "Discord", true).clicked {
            self.open_discord(ui,cx);
            return;
        }
        if button(
            ui,
            th,
            id("calls.sheet"),
            rect(x + 218., y, 91., 26.),
            "\u{E81C}",
            &t("Recent"),
            false,
        )
        .clicked
        {
            self.offset = 0;
            self.stop();
            if cx.settings.call_history && self.svc.is_some() {
                self.load();
            }
            self.sheet = Sheet::Recent;
        }
        if button(
            ui,
            th,
            id("calls.audio"),
            rect(x + 315., y, 89., 26.),
            "\u{E7F6}",
            &t("Audio"),
            false,
        )
        .clicked
        {
            self.offset = 0;
            self.stop();
            self.sheet = Sheet::Audio;
            if let Some(v) = &self.svc {
                v.audio.refresh_devices()
            }
        }
        self.idle(ui, cx, x, y + 34., &snap)
    }
}
impl CallsPage {
    fn idle(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32, a: &Snapshot) {
        let th = cx.th;
        fill_shape(ui, th, rect(x, y, 404., 102.), 16., &th.tile);
        let testing = self.check.is_some();
        let mic = rect(x + 11., y + 8., 100., 38.);
        if button(
            ui,
            th,
            id("calls.test"),
            mic,
            if testing { "\u{E71A}" } else { "\u{E720}" },
            &t(if testing { "Stop" } else { "Test mic" }),
            true,
        )
        .clicked
        {
            if testing {
                self.stop()
            } else if let Some(v) = &self.svc {
                if a.has_mic {
                    if a.mic_muted {
                        self.note("Unmute before testing your mic");
                        return;
                    }
                    self.check = Some(MicCheck::start(self.live, v.wake.clone()));
                    self.until = 0;
                } else {
                    self.note("No microphone found")
                }
            }
        }
        if let Some(m) = segment(
            ui,
            th,
            id("calls.mode"),
            rect(x + 244., y + 14., 148., 28.),
            &[&t("Replay"), &t("Live")],
            self.live as usize,
        ) {
            self.stop();
            self.live = m == 1
        }
        let phase = self.check.as_ref().map(MicCheck::phase);
        let level = self.check.as_ref().map_or(0., MicCheck::level);
        if testing {
            ui.wake_in(0.04)
        }
        for i in 0..20 {
            let h = 4. + 22. * (level * 2. - i as f32 / 20.).clamp(0., 1.);
            fill_shape(
                ui,
                th,
                rect(x + 118. + i as f32 * 5.6, y + 28. - h / 2., 3., h),
                1.5,
                th.accent,
            );
        }
        let mut hint = match phase {
            Some(Phase::Live) => t("Listening live · use headphones"),
            Some(Phase::Listen) => t("Speak now, then pause for replay"),
            Some(Phase::Play) => t("Playing back"),
            Some(Phase::Starting) => t("Opening microphone…"),
            Some(Phase::Error) => {
                self.stop();
                self.note("The microphone couldn't be opened");
                String::new()
            }
            Some(Phase::Done) => {
                let result = self.check.as_ref().and_then(MicCheck::verdict);
                self.stop();
                let (text, fix) = verdict(result, a.mic_volume);
                self.note(text);
                self.until = time::tick_ms() + 12000;
                self.fix = fix;
                String::new()
            }
            None => t(if self.live {
                "Hear yourself as you speak · use headphones"
            } else {
                "Tap the mic, speak, then pause for replay"
            }),
        };
        if self.until > time::tick_ms() {
            hint = self.note.clone();
            ui.wake_in(0.5);
            if ui
                .interact(id("calls.fix"), rect(x + 12., y + 47., 380., 22.))
                .clicked
            {
                if let Some(v) = &self.svc {
                    match self.fix {
                        Some(0.) => {
                            self.sheet = Sheet::Audio;
                            v.audio.refresh_devices()
                        }
                        Some(n) => v.audio.set_mic_volume((a.mic_volume + n).clamp(0., 1.)),
                        None => {}
                    }
                }
                self.until = 0;
            }
        }
        ui.cv.text(
            &hint,
            rect(x + 12., y + 47., 380., 22.),
            &th.text_dim(11.).middle().trim(),
        );
        let name = if self.svc.is_none() {
            "Studio microphone"
        } else if a.has_mic {
            &a.mic_name
        } else {
            "No microphone"
        };
        let device = rect(x + 8., y + 69., 166., 25.);
        let res = pixo_kit::row_button(ui, th, id("calls.pick.input"), device);
        ui.tip(&res, device, name);
        if res.clicked {
            self.stop();
            self.input = true;
            self.offset = 0;
            self.sheet = Sheet::Audio;
            if let Some(v) = &self.svc {
                v.audio.refresh_devices();
            }
        }
        icon(
            ui,
            th,
            rect(x + 8., y + 69., 20., 25.),
            "\u{E720}",
            12.,
            false,
        );
        ui.cv.text(
            name,
            rect(x + 31., y + 69., 141., 25.),
            &th.text(11.).middle().trim(),
        );
        let mut vol = if self.svc.is_some() {
            a.mic_volume
        } else {
            0.72
        };
        if slider(
            ui,
            th,
            id("calls.gain"),
            rect(x + 181., y + 78., 90., 7.),
            &mut vol,
            &accent_fill(th),
            SliderLook::Pill,
            false,
        )
        .changed
        {
            if let Some(v) = &self.svc {
                v.audio.set_mic_volume(vol)
            }
        }
        ui.cv.text(
            &format!("{}%", (vol * 100.).round()),
            rect(x + 273., y + 69., 37., 25.),
            &th.text_dim(10.5).middle().right(),
        );
        if button(
            ui,
            th,
            id("calls.mute"),
            rect(x + 316., y + 68., 80., 27.),
            if a.mic_muted { "\u{E74F}" } else { "\u{E720}" },
            &t(if a.mic_muted { "Unmute" } else { "Mute" }),
            a.mic_muted,
        )
        .clicked
        {
            if let Some(v) = &self.svc {
                v.audio.toggle_mic()
            }
        }
        if let Some((app, who)) = &self.ring {
            ui.cv.text(
                &format!("{} · {}", app, who),
                rect(x, y + 118., 202., 32.),
                &th.title(13.).middle().trim(),
            );
            if cx.settings.call_buttons {
                for (i, (label, act, style)) in [
                    ("Answer", Act::Answer, Tone::Accent),
                    ("Decline", Act::Decline, Tone::Danger),
                ]
                .into_iter()
                .enumerate()
                {
                    if capsule(
                        ui,
                        th,
                        id(label),
                        rect(x + 210. + i as f32 * 100., y + 118., 94., 32.),
                        &t(label),
                        style,
                    )
                    .clicked
                    {
                        self.action(act, cx.settings.call_shortcuts)
                    }
                }
            }
            return;
        }
        ui.cv.text(
            &t("Start a call"),
            rect(x, y + 107., 230., 22.),
            &th.title(12.).middle().trim(),
        );
        if cx.settings.call_history {
            if let Some((app, _, _, length)) = self.history.as_ref().and_then(|h| h.first()) {
                let text = format!("{}  ·  {}  ·  {}", t("Last"), app, elapsed(*length));
                ui.cv.text(
                    &text,
                    rect(x + 105., y + 107., 225., 22.),
                    &th.text_dim(10.5).right().middle().trim(),
                );
            }
        }
        self.list_apps();
        let demo = ["Discord", "Teams", "Zoom", "WhatsApp"];
        let count = if self.svc.is_none() {
            4
        } else {
            self.apps.len()
        };
        if count == 0 {
            ui.cv.text(
                &t("Open a call in your app to see controls here"),
                rect(x, y + 131., 404., 29.),
                &th.text_dim(12.).middle().trim(),
            );
        }
        if count > 4
            && capsule(
                ui,
                th,
                id("calls.more"),
                rect(x + 340., y + 105., 64., 22.),
                &t("More"),
                Tone::Plain,
            )
            .clicked
        {
            self.offset = (self.offset + 4) % count
        }
        for i in 0..count.min(4) {
            let j = (i + self.offset) % count;
            let label = self
                .apps
                .get(j)
                .map_or_else(|| demo[j], |e| e.name.as_str());
            let tile = rect(x + 102.5 * i as f32, y + 131., 96., 36.);
            let image = rect(tile.x + 7., tile.y + 8., 20., 20.);
            pixo_kit::faded_surface(ui, tile, th.pills.unwrap_or(th.ink), 0.065, false);
            // An index refresh can reorder tiles between press and release.
            let target = self.apps.get(j).map_or(label, |e| e.target.as_str());
            let res = pixo_kit::row_button(ui, th, mix(id("calls.start"), id(target)), tile);
            ui.tip(&res, tile, label);
            if !self
                .svc
                .as_ref()
                .zip(self.apps.get(j))
                .is_some_and(|(v, e)| self.icons.draw(ui, &v.wake, &e.target, image, 4.))
            {
                icon(ui, th, image, "\u{E717}", 14., true);
            }
            ui.cv.text(
                label,
                rect(tile.x + 32., tile.y, 60., tile.h),
                &th.text(11.).semibold().middle().trim(),
            );
            if res.clicked {
                if let (Some(index), Some(entry)) = (self.index.get(), self.apps.get(j)) {
                    if cx.settings.search_learn || cx.settings.search_frequent {
                        index.used(entry);
                    }
                    actions::launch(entry.target.clone());
                    cx.cmds.push(Cmd::Close)
                }
            }
        }
    }
}
fn verdict(v: Option<pixo_audio::Verdict>, vol: f32) -> (&'static str, Option<f32>) {
    match v {
        None => ("The microphone couldn't be opened", None),
        Some(v) if !v.heard => ("Didn't hear you · check the mic in Audio", Some(0.)),
        Some(v) if v.clipping > 0.06 => ("Too loud · click to lower", Some(-0.15)),
        Some(v) if v.loudness < 0.3 && vol < 0.97 => ("A bit quiet · click to raise", Some(0.15)),
        _ => ("You sound good ✓", None),
    }
}

impl CallsPage {
    fn in_call(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32, a: &Snapshot) {
        let th = cx.th;
        let now = ui.st.time;
        let muted = a.mic_muted;
        let (key, name, start) = self.active.clone().unwrap();
        let v = self.svc.clone();
        let peak = v.as_ref().and_then(|svc| svc.audio.mic_peak());
        let gate = self.gate.get_or_insert_with(VoiceGate::new);
        if now - self.last >= 0.08 {
            if let Some(peak) = peak {
                gate.feed(peak as f64, (now - self.last).min(0.2));
                self.total += 1;
                self.spoken += u64::from(gate.voiced && !muted);
            }
            self.last = now;
        }
        ui.wake_in(if self.end.is_some() { 0.025 } else { 0.09 });
        let speech = gate.voiced && !muted;
        let green = th.c(pixo_kit::sys::GREEN);
        let red = th.c(pixo_kit::sys::RED);
        let pic = rect(x, y + 2., 32., 32.);
        if !v
            .as_ref()
            .is_some_and(|v| self.icons.draw(ui, &v.wake, &key, pic, 9.))
        {
            ui.cv
                .fill_circle(pic.center(), 16., th.c(pixo_ui::rgb(0x5865F2)));
            ui.cv.text(
                "\u{E717}",
                pic,
                &pixo_ui::TextStyle::icon(15., pixo_ui::rgb(0xFFFFFF)),
            );
        }
        ui.cv.text(
            &name,
            rect(x + 42., y, 169., 20.),
            &th.title(14.).middle().trim(),
        );
        let clock = elapsed(time::tick_ms().saturating_sub(start) / 1000);
        ui.cv.text(
            &clock,
            rect(x + 204., y + 3., 68., 29.),
            &th.number(13.).color(green).middle().right(),
        );
        let amp = ui.tween(
            id("calls.amp"),
            if muted { 0. } else { peak.unwrap_or(0.).sqrt() },
            0.14,
            pixo_ui::Ease::OutCubic,
        );
        for (i, factor) in [0.3, 0.6, 1., 0.55, 0.8, 0.4, 0.7, 0.35]
            .into_iter()
            .enumerate()
        {
            let h = 3. + amp * factor * 22.;
            ui.cv.fill_rrect(
                rect(x + 282. + i as f32 * 5., y + 18. - h / 2., 3., h),
                1.5,
                if speech { green } else { th.dim.a(0.55) },
            );
        }
        let back = rect(x + 329., y + 2., 32., 32.);
        let res =
            pixo_kit::circle_button_in(ui, th, id("calls.return"), back, "\u{E8A7}", 14., th.ink);
        ui.tip(&res, back, &t("Back to call"));
        if res.clicked {
            self.run_action(None, false, None);
        }
        let end = rect(x + 369., y + 1., 34., 34.);
        ui.cv.fill_circle(end.center(), 17., red.a(0.2));
        let response =
            pixo_kit::circle_button_in(ui, th, id("calls.end"), end, "\u{E778}", 17., red);
        ui.tip(&response, end, &t("Hold to end the call"));
        if response.pressed {
            self.end = Some(now);
        }
        if !response.held || !response.hovered {
            self.end = None;
        }
        if let Some(at) = self.end {
            let fraction = ((now - at) / 0.8).clamp(0., 1.) as f32;
            ui.cv
                .fill_rrect(rect(end.x, end.bottom() + 1., 34. * fraction, 2.), 1., red);
            if fraction >= 1. {
                self.end = None;
                self.action(Act::HangUp, cx.settings.call_shortcuts)
            }
        } else if response.clicked {
            self.note("Hold to end the call");
        }
        let hint = if self.until > time::tick_ms() {
            self.note.clone()
        } else if muted
            && self.gate.as_ref().is_some_and(|g| g.voiced)
            && cx.settings.muted_talk_warning
        {
            t("You're muted!")
        } else if self.ptt {
            t("Talking…")
        } else if muted {
            t("Muted · hold to talk")
        } else if !a.has_mic {
            t("No microphone")
        } else if self.total == 0 {
            t("Mic active")
        } else {
            format!("{} {}%", t("Talked"), self.spoken * 100 / self.total)
        };
        let hint_rect = rect(x + 42., y + 19., 158., 18.);
        ui.cv
            .text(&hint, hint_rect, &th.text_dim(10.5).middle().trim());
        let info = ui.interact(id("calls.summary"), hint_rect);
        ui.tip(&info, hint_rect, &hint);
        let mic = rect(x, y + 48., 61., 65.);
        let tint = if muted || self.fx.deaf.is_some() {
            red
        } else {
            green
        };
        ui.cv.fill_circle(
            pixo_ui::pt(mic.cx(), mic.y + 22.),
            22.,
            tint.a(if speech { 0.45 } else { 0.19 }),
        );
        let b = pixo_kit::circle_button_in(
            ui,
            th,
            id("calls.ptt"),
            rect(mic.cx() - 22., mic.y, 44., 44.),
            if muted { "\u{ED06}" } else { "\u{E720}" },
            20.,
            tint,
        );
        ui.claim_drag(&b);
        if b.pressed && muted { ui.wake_in(0.31); }
        ui.tip(
            &b,
            mic,
            &t(if muted {
                "Hold to talk"
            } else {
                "Mute microphone"
            }),
        );
        ui.cv.text(
            &t(if self.fx.deaf.is_some() {
                "Deafened"
            } else if muted {
                "Unmute"
            } else {
                "Mute"
            }),
            rect(x, y + 95., 61., 17.),
            &th.text(10.5).semibold().middle().center().trim(),
        );
        if let Some(v) = &v {
            if self.fx.deaf.is_none() {
                if b.pressed && muted {
                    self.press = Some(now)
                }
                if b.held && self.press.is_some_and(|s| now - s >= 0.3) && !self.ptt {
                    self.ptt = true;
                    v.audio.set_mic_muted(false)
                }
                if b.released {
                    if self.ptt {
                        v.audio.set_mic_muted(true)
                    } else if b.clicked {
                        v.audio.toggle_mic()
                    }
                    self.ptt = false;
                    self.press = None;
                }
            }
        }
        let app = a.apps.iter().find(|a| match_app(&key, a));
        for (row, glyph, label, level, device, tint) in [
            (
                0,
                "\u{E720}",
                "Microphone level",
                a.has_mic.then_some(a.mic_volume),
                &a.mic_name,
                green,
            ),
            (
                1,
                "\u{E767}",
                "Call volume",
                app.map(|app| app.volume),
                &a.output_name,
                th.c(pixo_ui::rgb(0x74B8FF)),
            ),
        ] {
            let left = x + row as f32 * 207.;
            let cy = y + 135.;
            ui.cv.text(
                glyph,
                rect(left, cy - 10., 18., 20.),
                &pixo_ui::TextStyle::icon(12., tint),
            );
            if let Some(mut value) = level {
                let sid = if row == 0 {
                    id("calls.live.gain")
                } else {
                    id("calls.volume")
                };
                let bar = rect(left + 23., cy - 3., 135., 6.);
                let response = slider(
                    ui,
                    th,
                    sid,
                    bar,
                    &mut value,
                    &tint.into(),
                    SliderLook::Pill,
                    false,
                );
                if response.changed {
                    if let Some(v) = &v {
                        if row == 0 {
                            v.audio.set_mic_volume(value);
                        } else if let Some(app) = app {
                            v.audio.set_app_volume(&app.key, value);
                        }
                    }
                }
                ui.cv.text(
                    &format!("{}%", (value * 100.).round()),
                    rect(left + 158., cy - 9., 39., 18.),
                    &th.number(10.5).middle().right(),
                );
            } else {
                ui.cv.text(
                    &t(if row == 0 {
                        "No microphone"
                    } else {
                        "Waiting for call audio"
                    }),
                    rect(left + 23., cy - 9., 171., 18.),
                    &th.text_dim(10.5).middle().trim(),
                );
            }
            let area = rect(x + row as f32 * 151., y + 157., 145., 41.);
            let caption = t(if row == 0 { "Microphone" } else { "Output" });
            let hit = visual::device(ui, th, area, row, &caption, device, glyph, tint);
            ui.tip(&hit, area, &format!("{} · {}", t(label), device));
            if hit.clicked {
                self.input = row == 0;
                self.sheet = Sheet::Audio;
                self.offset = 0;
                if let Some(v) = &v {
                    v.audio.refresh_devices();
                }
            }
        }
        let chat = rect(x + 302., y + 157., 102., 41.);
        let discord = is_discord(&key);
        if button(ui, th, id("calls.chat"), chat, "\u{E8BD}", &t(if discord {"Room"} else {"Chat"}), true).clicked {
            if discord {
                self.open_discord(ui,cx);
            } else {
                self.sheet = Sheet::Chat;
                self.offset = 0;
                self.refresh_chats();
            }
        }
        let available = controls(calls::app_of(&key, ""), cx.settings.call_shortcuts);
        let rows = if available.len() > 5 { 2 } else { 1 };
        let cols = available.len().div_ceil(rows);
        let step = 342. / cols as f32;
        for (slot, i) in available.into_iter().enumerate() {
            let on = match i {
                3 => self.fx.deaf.is_some(),
                4 => self.fx.presenter,
                5 => self.fx.quiet,
                _ => false,
            };
            let r = rect(
                x + 66. + step * (slot % cols) as f32,
                y + 44. + 38. * (slot / cols) as f32,
                step - 4.,
                if rows == 1 { 71. } else { 34. },
            );
            let response = visual::tile(ui, th, r, i, on);
            if i == 5 {
                let hint = if on {
                    t("Restore other apps’ volume")
                } else {
                    format!("{} {}%", t("Quiet others to"), cx.settings.call_quiet_level.clamp(0, 100))
                };
                ui.tip(&response, r, &hint);
            }
            if !response.clicked {
                continue;
            }
            let Some(v) = &v else {
                continue;
            };
            match i {
                3 => {
                    if on {
                        self.fx.undeafen(&v.audio)
                    } else {
                        self.fx.deaf = Some((a.mic_muted, a.muted));
                        v.audio.set_mic_muted(true);
                        v.audio.set_muted(true)
                    }
                }
                4 => {
                    self.fx.presenter = !on;
                    if !on {
                        if !v.focus.is_on() {
                            v.focus.set(true);
                            self.fx.focus = true
                        }
                        self.fx.icons = cx.settings.presenter_hides_icons
                            && shell::desktop_icons_shown() == Some(true)
                            && shell::toggle_desktop_icons();
                    } else {
                        if self.fx.focus && !cx.settings.call_focus {
                            v.focus.set(false);
                            self.fx.focus = false
                        }
                        if self.fx.icons && shell::desktop_icons_shown() == Some(false) {
                            shell::toggle_desktop_icons();
                        }
                        self.fx.icons = false;
                    }
                }
                5 => {
                    if on {
                        self.fx.unquiet(&v.audio)
                    } else {
                        self.fx.quiet = true;
                        self.fx.duck(&v.audio, &key, cx.settings.call_quiet_level)
                    }
                }
                7 => {
                    cx.cmds.push(Cmd::Close);
                    actions::system(b'S' as u16)
                }
                _ => self.action(
                    match i {
                        0 => Act::Camera,
                        1 => Act::Share,
                        2 => Act::Hand,
                        _ => Act::Chat,
                    },
                    cx.settings.call_shortcuts,
                ),
            }
        }
    }
    fn sheet_body(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32, a: &Snapshot) {
        let th = cx.th;
        let (count, slots) = match self.sheet {
            Sheet::Audio => {
                if let Some(i) = pixo_kit::tab_segment(
                    ui,
                    th,
                    id("calls.devices"),
                    rect(x, y, 404., 29.),
                    &[&t("Hear with"), &t("Speak with")],
                    self.input as usize,
                ) {
                    self.input = i == 1;
                    self.offset = 0
                }
                let list = if self.input { &a.inputs } else { &a.outputs };
                if self.offset >= list.len() {
                    self.offset = 0;
                }
                for (i, d) in list.iter().skip(self.offset).take(4).enumerate() {
                    if capsule(
                        ui,
                        th,
                        mix(id("calls.device"), i as u64),
                        rect(x, y + 36. + 32. * i as f32, 404., 27.),
                        &d.name,
                        tone(d.is_default),
                    )
                    .clicked
                    {
                        if let Some(v) = &self.svc {
                            v.audio.set_default_device(&d.id)
                        }
                    }
                }
                if list.is_empty() {
                    ui.cv.text(
                        &t("No devices found"),
                        rect(x, y + 41., 404., 26.),
                        &th.text_dim(12.).middle(),
                    );
                }
                (list.len(), 4)
            }
            Sheet::Chat => self.chat_body(ui, cx, x, y),
            Sheet::Discord => return self.discord_body(ui, cx, x, y),
            Sheet::Recent => {
                if !cx.settings.call_history || self.history.as_ref().is_none_or(Vec::is_empty) {
                    pixo_kit::companion::illustration(ui, cx, rect(x + 171., y + 14., 62., 33.), "\u{E717}");
                    ui.cv.text(
                        &t(if cx.settings.call_history && self.history_load.is_some() {
                            "Loading…"
                        } else if cx.settings.call_history {
                            "No recent calls"
                        } else {
                            "Call history is off"
                        }),
                        rect(x, y + 50., 404., 24.),
                        &th.title(13.).center().middle(),
                    );
                    if !cx.settings.call_history
                        && capsule(ui, th, id("calls.history.settings"),
                            rect(x + 124., y + 82., 156., 28.), &t("Settings"), Tone::Selected).clicked
                    {
                        cx.cmds.push(Cmd::OpenPrefs("Calls".into()));
                    }
                    return;
                }
                let h = self.history.as_mut().unwrap();
                if self.offset >= h.len() {
                    self.offset = 0;
                }
                for (i, (app, name, at, length)) in h.iter().skip(self.offset).take(4).enumerate() {
                    let when = time::local_from_unix(*at);
                    let b = rect(x, y + 32. * i as f32, 404., 30.);
                    let entry = self
                        .apps
                        .iter()
                        .find(|e| app.to_lowercase().contains(&e.name.to_lowercase()));
                    let image = rect(x + 4., b.y + 5., 20., 20.);
                    let res = pixo_kit::row_button(ui, th, mix(id("calls.history"), i as u64), b);
                    if !entry
                        .zip(self.svc.as_ref())
                        .is_some_and(|(e, s)| self.icons.draw(ui, &s.wake, &e.target, image, 4.))
                    {
                        icon(ui, th, image, "\u{E717}", 13., true);
                    }
                    ui.cv.text(
                        name,
                        rect(x + 31., b.y, 159., 30.),
                        &th.text(12.).semibold().middle().trim(),
                    );
                    ui.cv.text(
                        &format!(
                            "{:02}/{:02}  {:02}:{:02}",
                            when.month, when.day, when.hour, when.minute
                        ),
                        rect(x + 198., b.y, 110., 30.),
                        &th.text_dim(11.).middle(),
                    );
                    ui.cv.text(
                        &elapsed(*length),
                        rect(x + 312., b.y, 86., 30.),
                        &th.number(12.).middle().right(),
                    );
                    ui.tip(&res, b, &format!("{} · {}", app, name));
                    if res.clicked {
                        if let Some(e) = entry {
                            actions::launch(e.target.clone());
                            cx.cmds.push(Cmd::Close)
                        }
                    }
                }
                if capsule(
                    ui,
                    th,
                    id("calls.clear"),
                    rect(x, y + 133., 92., 26.),
                    &t("Clear"),
                    Tone::Danger,
                )
                .clicked
                {
                    h.clear();
                    self.offset = 0;
                    if self.svc.is_some() { self.history_saves.save(HISTORY, h.clone()); }
                    ui.animate();
                }
                (h.len(), 4)
            }
            Sheet::Main => return,
        };
        let wheel = if count > slots {
            pixo_kit::wheel_step(ui, id("calls.list.wheel"), rect(x, y, 404., 164.))
        } else {
            0.
        };
        if count > slots
            && button(
                ui,
                th,
                id("calls.next"),
                rect(x + 234., y - 35., 87., 26.),
                "\u{E76C}",
                &t("More"),
                false,
            )
            .clicked
        {
            self.offset = if self.offset + slots >= count {
                0
            } else {
                self.offset + slots
            }
        } else if wheel != 0. {
            self.offset = scroll_page(self.offset, slots, count, wheel);
            ui.animate();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_can_resolve_during_a_call_but_a_new_start_resets_controls() {
        let mut a = (r"C:\Apps\Chrome.EXE".to_owned(), "Chrome".to_owned(), 100);
        assert!(program(&a.0).eq_ignore_ascii_case("chrome"));
        let original = a.clone();
        a.1 = "Alice".into();
        assert!(!changed_call(Some(&original), Some(&a)));
        a.2 += 10000;
        assert!(changed_call(Some(&original), Some(&a)));
        assert!(changed_call(Some(&a), None));
    }

    #[test]
    fn imported_history_preserves_caller_and_duration() {
        let sample = serde_json::json!({"Name":"Teams","With":"Alex","Key":"Teams","Start":"2026-04-23T10:23:45Z","Seconds":59});
        let got = legacy_records(&[sample, serde_json::Value::Null]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, "Alex");
        assert_eq!(got[0].3, 59);
    }

    #[test]
    fn render_dashboard_and_sheets_across_themes() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let surface = g.offscreen(440, 216, 1.).unwrap();
        for theme in ["neon", "crystal", "mono"] {
            let th = pixo_kit::Theme::for_key(theme, 12);
            let mut settings = Settings::default();
            let mut cmds = Vec::new();
            let mut menu = Default::default();
            let mut cx = Cx {
                th: &th,
                settings: &mut settings,
                cmds: &mut cmds,
                menu: &mut menu,
                current: true,
            };
            let mut page = CallsPage::sample();
            let mut input = pixo_ui::Input::default();
            let mut state = pixo_ui::UiState::default();
            for (i, sheet) in [
                Sheet::Main,
                Sheet::Recent,
                Sheet::Audio,
                Sheet::Chat,
                Sheet::Main,
                Sheet::Main,
                Sheet::Discord,
                Sheet::Discord,
                Sheet::Discord,
            ]
            .into_iter()
            .enumerate()
            {
                page.sheet = sheet;
                let app = if i == 5 { "Teams" } else { "Discord" };
                if i >= 3 {
                    page.active = Some((
                        format!("{app}.exe"),
                        app.to_owned(),
                        time::tick_ms().saturating_sub(160000),
                    ));
                    page.total = 100;
                    page.spoken = 71;
                }
                let mut cv = surface.begin(&g);
                cv.fill_rect(rect(0., 0., 440., 216.), &th.body);
                let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64);
                if i >= 6 {
                    page.discord.preview(i-6);
                    page.draw(&mut ui,&mut cx,rect(0.,0.,440.,216.));
                } else if i >= 4 {
                    let snapshot = Snapshot {
                        has_mic: true,
                        mic_volume: 0.83,
                        mic_name: "Studio microphone".into(),
                        output_name: "Cloud II Headphones".into(),
                        apps: vec![pixo_audio::App {
                            key: format!("{app}.exe"),
                            volume: 1.,
                            ..Default::default()
                        }],
                        ..Default::default()
                    };
                    page.in_call(&mut ui, &mut cx, 18., 6., &snapshot);
                } else {
                    page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
                }
                surface.end(&g, ui.end()).unwrap();
                if let Some(dir) = std::env::var_os("PIXO_CALLS_PREVIEW") {
                    surface
                        .save_png(
                            &g,
                            &std::path::PathBuf::from(dir).join(format!("{theme}-{i}.png")),
                        )
                        .unwrap();
                }
            }
        }
    }

    #[test]
    fn mic_corrections() {
        let mut v = pixo_audio::Verdict::default();
        assert_eq!(verdict(Some(v), 0.6).1, Some(0.));
        v.heard = true;
        assert_eq!(verdict(Some(v), 0.6).1, Some(0.15));
        assert_eq!(verdict(Some(v), 1.).1, None);
        v.clipping = 0.1;
        assert_eq!(verdict(Some(v), 0.6).1, Some(-0.15));
    }
    #[test]
    fn timer() {
        assert_eq!(elapsed(61), "1:01");
        assert_eq!(elapsed(3601), "1:00:01");
    }
    #[test]
    fn calls_ending_while_history_loads_stay_first() {
        let mut p = CallsPage::sample();
        let (tx, rx) = std::sync::mpsc::channel();
        p.history_load = Some(rx);
        let row = |n| ("App".into(), format!("Call {n}"), n, 10);
        p.recent_ends.extend([row(31), row(32)]);
        p.receive_history(false);
        assert!(p.history.is_none());
        tx.send((1..=30).rev().map(row).collect()).unwrap();
        p.receive_history(false);
        assert!(p.recent_ends.is_empty());
        assert_eq!(p.history.as_ref().unwrap(), &(3..=32).rev().map(row).collect::<Vec<_>>());
    }

    #[test]
    fn preview_is_disconnected() {
        let p = CallsPage::sample();
        assert!(p.svc.is_none() && p.index.get().is_none() && p.check.is_none());
    }
}

#[test]
fn reopen_keeps_reply_draft_for_same_call() {
    let mut p = CallsPage::sample();
    p.sheet = Sheet::Chat;
    p.message = "draft".into();
    p.hidden();
    assert!(p.sheet == Sheet::Chat && p.message == "draft");
}
