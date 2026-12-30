use super::*;
use pixo_kit::pages::GAMING;
use pixo_page_gaming::{
    profiles::{Automation, Profile},
    GamingPage, Pick, Shared,
};
use pixo_search::launcher::LauncherIndex;

pub(super) struct Bridge {
    feed: Shared,
    pub(super) redraw: std::sync::Arc<std::sync::atomic::AtomicBool>,
    launcher: std::sync::Arc<std::sync::OnceLock<LauncherIndex>>,
    automation: Automation,
    active: Option<(u32, usize)>,
    prefs: Profile,
    live_at: f64,
    had_live: bool,
    pub(super) quiet: bool,
    pub(super) hide: bool,
    due: bool,
    summary_until: f64,
}
impl Bridge {
    pub(super) fn attach(
        view: &mut View,
        launcher: std::sync::Arc<std::sync::OnceLock<LauncherIndex>>,
    ) -> Self {
        let redraw = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pending = redraw.clone();
        let wake = waker();
        let page = GamingPage::new(
            std::sync::Arc::new(move || {
                pending.store(true, std::sync::atomic::Ordering::Release);
                wake()
            }),
            launcher.clone(),
            |kind| {
                crate::picker::choose_named(
                    kind == Pick::Folder,
                    kind == Pick::Games,
                    match kind {
                        Pick::Json => "Choose a library or achievements JSON file",
                        Pick::Games => "Choose a game or shortcut",
                        Pick::Folder => "Choose a game or library folder",
                    },
                )
                .map_err(|_| "Couldn’t open the file picker".into())
            },
        );
        let feed = page.feed.clone();
        view.set_page(GAMING, Box::new(page));
        Self {
            feed,
            redraw,
            launcher,
            automation: Default::default(),
            active: None,
            prefs: Profile::default(),
            live_at: 0.,
            had_live: false,
            quiet: false,
            hide: false,
            due: false,
            summary_until: 0.,
        }
    }
}
impl Notch {
    pub(super) fn sync_gaming(&mut self) {
        let now = self.now();
        let b = &mut self.gaming;
        if let Some(reset) = b.feed.borrow_mut().reset.take() {
            self.game.reset_history(reset);
        }
        let target = self
            .game
            .active_game()
            .filter(|_| self.game.game_focused() && !self.session_locked);
        let active = target.map(|(pid, _)| (pid, pixo_page_gaming::library_revision()));
        if active != b.active {
            b.prefs = target
                .map(|(_, path)| pixo_page_gaming::profile(path))
                .unwrap_or_default();
            b.active = active;
        }
        if b.prefs != Profile::default() || b.launcher.get().is_some() {
            let launcher = b.launcher.get_or_init(|| LauncherIndex::new(waker()));
            b.due |= b.automation.tick(
                target.map(|(pid, path)| (path, pid, &b.prefs)),
                Instant::now(),
                launcher,
            );
        }
        let changed = b.quiet != b.prefs.dnd;
        b.quiet = b.prefs.dnd;
        b.hide = b.prefs.hide_notch;
        if let Some(s) = self.game.take_report() {
            b.due = false;
            if self.view.settings.gaming_reports
                && self.view.settings.gaming_history
                && !self.session_locked
            {
                b.feed.borrow_mut().report = Some(s);
                b.summary_until = now + 15.;
            }
        }
        let visible = self.view.mode == Mode::Expanded && self.view.page == GAMING;
        if visible && now >= b.live_at {
            let live = self.game.live_session();
            let tracked = self.game.active_game().and_then(|(pid, path)| {
                pixo_page_gaming::identify(path).map(|(key, _)| (key, pid))
            });
            if b.feed.borrow().active != tracked {
                b.feed.borrow_mut().active = tracked;
                self.dirty = true;
            }
            if live.is_some() || b.had_live {
                b.had_live = live.is_some();
                b.feed.borrow_mut().live = Some(live);
                self.dirty = true;
            }
            b.live_at = now + 1.;
        }
        if !visible {
            b.live_at = 0.
        }
        if std::mem::take(&mut b.feed.borrow_mut().react)
            && visible
            && self.view.settings.notch_face
        {
            self.view.face.react("On", now);
            self.dirty = true;
        }
        if self.session_locked {
            b.summary_until = 0.;
            b.due = false
        }
        if changed {
            self.sync_alerts()
        }
        if !self.view.mode.is_base()
            || self.view.settings.locked
            || self.view.notice.is_some()
            || self.view.game.is_some()
            || self.fullscreen
            || self.services.focus.is_on()
            || !self.view.shown
            || self.gaming.quiet
            || self.gaming.hide
            || !self.view.order.contains(&GAMING)
            || self.view.update_sheet.is_some()
        {
            return;
        }
        let b = &mut self.gaming;
        let (title, sub, action) = if b.due {
            b.due = false;
            (
                "Break reminder".to_string(),
                "Time to stretch".to_string(),
                None,
            )
        } else if b.summary_until > now && active.is_none() && self.view.settings.gaming_reports {
            b.summary_until = 0.;
            let feed = b.feed.borrow();
            let Some(s) = &feed.report else { return };
            let mut sub = if s.seconds < 60 {
                format!("{} s", s.seconds)
            } else {
                format!("{} min", s.seconds / 60)
            };
            if let Some(f) = s.fps {
                sub.push_str(&format!("   ·   {f:.0} FPS avg"))
            }
            (
                s.name.clone(),
                sub,
                Some(crate::device_feedback::Action::Page(GAMING)),
            )
        } else {
            return;
        };
        self.run(Cmd::Notice {
            title,
            sub,
            glyph: "\u{E7FC}".into(),
        });
        if let Some(n) = &mut self.view.notice {
            n.action = action;
            n.until = now + self.view.settings.alert_duration(5.);
        }
    }
}
