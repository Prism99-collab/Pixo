//! A profile is an overlay on the current preferences. The caller applies its
//! visual and notification policy only while this game is in the foreground.
//! Neither the policy nor the audio worker writes back to global preferences.

mod companion;
mod volume;

pub use companion::{companions, open_mixer};
use pixo_search::launcher::LauncherIndex;
use serde::{Deserialize, Serialize};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
};

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub dnd: bool,
    pub hide_notch: bool,
    /// None inherits the global setting, including later changes to it.
    pub fps: Option<bool>,
    pub scale: Option<f32>,
    /// 0xRRGGBB.
    pub color: Option<u32>,
    /// Absolute per-session volume in percent. Mute is independent.
    pub volume: Option<u8>,
    /// Minutes of foreground play. Zero disables the reminder.
    pub break_minutes: u16,
    /// An exact installed app target from the Pixo launcher index.
    pub companion: Option<String>,
}

#[derive(Default)]
pub struct Automation {
    breaks: BreakClock,
    companion: companion::Companion,
    volume: volume::Controller,
}

impl Automation {
    /// Pass None on blur, exit or disable. True means one reminder is due now.
    pub fn tick(
        &mut self,
        game: Option<(&str, u32, &Profile)>,
        now: Instant,
        launcher: &LauncherIndex,
    ) -> bool {
        let game =
            game.filter(|(id, pid, _)| !id.is_empty() && *pid != 0 && *pid != std::process::id());
        self.volume
            .set(game.and_then(|(_, pid, p)| p.volume.filter(|&v| v <= 100).map(|v| (pid, v))));
        self.companion.set(
            game.and_then(|(_, pid, p)| p.companion.as_deref().map(|s| (pid, s))),
            launcher,
        );
        self.breaks
            .tick(game.map(|(id, pid, p)| (id, pid, p.break_minutes)), now)
    }

    /// Drain the final restore before the process exits.
    pub fn shutdown(&mut self) {
        self.companion = companion::Companion::default();
        self.volume.shutdown();
        self.breaks = BreakClock::default();
    }
}

impl Drop for Automation {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A PID can be reused while a background operation is pending. Hold only
/// synchronization rights and never wait for the game to terminate.
struct GameProcess(OwnedHandle);

impl GameProcess {
    fn open(pid: u32) -> Option<Self> {
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok()?;
            Some(Self(OwnedHandle::from_raw_handle(h.0)))
        }
    }

    fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 0) == WAIT_TIMEOUT }
    }
}

#[derive(Default)]
struct BreakClock {
    game: String,
    pid: u32,
    minutes: u16,
    played: Duration,
    last: Option<Instant>,
}

impl BreakClock {
    fn tick(&mut self, game: Option<(&str, u32, u16)>, now: Instant) -> bool {
        let Some((id, pid, minutes)) = game else {
            self.last = None;
            return false;
        };
        if id != self.game || pid != self.pid || minutes != self.minutes {
            *self = Self {
                game: id.to_owned(),
                pid,
                minutes,
                ..Self::default()
            };
        }
        if minutes == 0 {
            return false;
        }
        if let Some(last) = self.last.replace(now) {
            self.played += now.saturating_duration_since(last);
        }
        if self.played < Duration::from_secs(60 * u64::from(minutes)) {
            return false;
        }
        // A delayed tick must never create a burst of queued reminders.
        self.played = Duration::ZERO;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_empty_profiles_have_no_side_effects() {
        assert_eq!(
            serde_json::from_str::<Profile>("{}").unwrap(),
            Profile::default()
        );
        let p = Profile {
            fps: Some(false),
            volume: Some(0),
            ..Profile::default()
        };
        let saved = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Profile>(&saved).unwrap(), p);
    }

    #[test]
    fn breaks_count_only_foreground_play_and_never_queue() {
        let start = Instant::now();
        let mut clock = BreakClock::default();
        let mut tick = |game, seconds| clock.tick(game, start + Duration::from_secs(seconds));
        let game = Some(("one", 4, 1));
        assert!(!tick(game, 0));
        assert!(!tick(game, 40));
        assert!(!tick(None, 41));
        assert!(!tick(game, 300));
        assert!(tick(game, 320));
        assert!(!tick(game, 321));
        assert!(tick(game, 600));
        assert!(!tick(game, 601));
        assert!(!tick(Some(("one", 8, 1)), 661));
        assert!(!tick(Some(("two", 8, 1)), 721));
        assert!(!tick(Some(("two", 8, 0)), 921));
        assert!(!tick(Some(("two", 8, 1)), 1000));
    }
}
