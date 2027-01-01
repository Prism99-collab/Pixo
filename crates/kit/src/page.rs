//! What a page is to the notch: something that draws itself in a box and asks the shell for things.

use pixo_core::settings::Settings;
use pixo_ui::{Rect, Ui};

use crate::theme::Theme;

/// A page's box inside the open notch.
pub const PAGE_W: f32 = 440.0;
pub const PAGE_H: f32 = 216.0;
/// Space kept clear on each side of a page's content (a dense page uses 16).
pub const PAGE_INSET: f32 = 22.0;

/// Page numbers. They are saved in settings (the order of pages, hidden pages), so they never change.
pub mod pages {
    pub const HOME: usize = 0;
    pub const HARDWARE: usize = 1;
    pub const TOOLS: usize = 2;
    pub const CLIPBOARD: usize = 3;
    pub const COLORS: usize = 4;
    pub const SETTINGS: usize = 5;
    pub const CALLS: usize = 6;
    pub const FLOW: usize = 7;
    pub const SEARCH: usize = 8;
    pub const TERMINAL: usize = 9;
    pub const CONVERTER: usize = 10;
    pub const WEATHER: usize = 11;
    pub const AI_USAGE: usize = 12;
    pub const MUSIC: usize = 13;
    pub const DOWNLOADS: usize = 14;
    pub const PHONE: usize = 15;
    pub const TOOLBOX: usize = 16;
    pub const SALAT: usize = 17;
    pub const CLEANUP: usize = 18;
    pub const DESKS: usize = 19;
    pub const AUDIO: usize = pixo_core::settings::AUDIO_PAGE_ID as usize;
    pub const GAMING: usize = 21;
    pub const COUNT: usize = 22;

    pub const NAMES: [&str; COUNT] = ["", "Hardware", "Tools", "Clipboard & Files", "Colors", "Settings", "Calls", "Flow", "Search", "Terminal", "Converter", "Weather", "AI usage", "Music", "Downloads", "Phone", "Toolbox", "Salat times", "Cleanup", "Desks", "Audio", "Gaming"];
    pub const GLYPHS: [&str; COUNT] = ["\u{E80F}", "\u{E7F4}", "\u{E90F}", "\u{E8C8}", "\u{E790}", "\u{E713}", "\u{E717}", "\u{E821}", "\u{E721}", "\u{E756}", "\u{E8AB}", "\u{E706}", "\u{E9D9}", "\u{E8D6}", "\u{E896}", "\u{E8EA}", "\u{EC7A}", "\u{E708}", "\u{E75C}", "\u{E8A9}", "\u{E9E9}", "\u{E7FC}"];
    pub const DEFAULT_ORDER: [usize; COUNT] = [0, MUSIC, AUDIO, 7, DESKS, 8, 15, 6, HARDWARE, GAMING, 12, 11, 17, 2, 9, 10, 14, 16, 18, 3, 4, 5];

    /// The saved order made whole: every page once, unknown numbers dropped, new pages in their default place.
    pub fn order(saved: &[i32]) -> Vec<usize> {
        // Normalize old saved orders too, before inserting any newly added pages.
        let mut out: Vec<usize> = Vec::with_capacity(COUNT);
        out.push(HOME);
        for p in saved {
            let p = *p as usize;
            if p < COUNT && !out.contains(&p) {
                out.push(p);
            }
        }
        for (i, p) in DEFAULT_ORDER.iter().enumerate() {
            if !out.contains(p) {
                // after the page that comes before it by default, if that one is placed
                let at = DEFAULT_ORDER[..i].iter().rev().find_map(|b| out.iter().position(|x| x == b)).map(|x| x + 1).unwrap_or(if i == 0 { 0 } else { out.len() });
                out.insert(at.min(out.len()), *p);
            }
        }
        out
    }
}

/// What a page asks of the shell. Collected while drawing, carried out after the frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// Show this page (a page number).
    GoPage(usize),
    OpenBattery,
    OpenPowerSettings,
    ToggleEnergySaver,
    OpenLauncher,
    /// Open the Files scope with a filename. Never submit or execute the query.
    FindFile(String),
    PlaySpotify { title: String, artist: String },
    /// Preview a local context draft without submitting it.
    AskContext(String),
    PopChat,
    DockChat,
    TrimGraphics,
    StartTimer(u64),
    ChangeVolume { relative:bool, percent:i32 },
    SetMute(bool),
    SetRadio { kind: &'static str, on: Option<bool> },
    SetDesktopIcons(bool),
    AdjustBrightness { relative: bool, percent: i32 },
    ShowPixoPage(usize),
    RestoreDesk(String),
    Media(&'static str),
    Focus(Option<bool>),
    LockNotch,
    /// Close the notch.
    Close,
    /// Settings were changed: save them and apply what depends on them (theme, sizes, language).
    SettingsChanged,
    /// Settings are being tried (a colour dragged on the wheel): apply them, don't save yet.
    SettingsPreview,
    /// Open the settings window on a section.
    OpenPrefs(String),
    EditProfile(usize),
    /// A short message in the closed notch: icon glyph, title, line under it.
    Notice { glyph: String, title: String, sub: String },
    /// Keep the notch open even with the pointer away (a text box is in use, a file dialog is open).
    HoldOpen(bool),
    /// The page needs the keyboard: the notch's window may take focus.
    WantKeyboard(bool),
    DragFiles(Vec<std::path::PathBuf>),
    DragText(String),
    Quit,
}

impl Cmd {
    pub fn battery_click(ctrl: bool) -> Self {
        if ctrl { Self::ToggleEnergySaver } else { Self::OpenBattery }
    }
}

#[test]
fn normal_battery_click_is_navigation_only() {
    assert_eq!(Cmd::battery_click(false), Cmd::OpenBattery);
    assert_eq!(Cmd::battery_click(true), Cmd::ToggleEnergySaver);
}

/// What a page gets to draw with, besides the `Ui`.
pub struct Cx<'a> {
    pub th: &'a Theme,
    pub settings: &'a mut Settings,
    pub cmds: &'a mut Vec<Cmd>,
    /// The one pop-up menu (the shell draws it over everything).
    pub menu: &'a mut crate::controls::Menu,
    /// This page is the one in view (false while it slides past as a neighbour).
    pub current: bool,
}

/// Already available page state for the companion. Never read a sensor or start work here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FaceSignal {
    #[default]
    Quiet,
    Busy, Unread, Linked, Playing,
    Comfortable, Warm, Strained,
    Sun, Moon, Overcast, Chilly, Rain, Storm, Hot,
}

pub trait Page {
    fn face_signal(&self) -> FaceSignal { FaceSignal::Quiet }
    /// Draws the page in `r` (PAGE_W × its height). Called only while the notch is open and the page is in view.
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect);
    /// A nested horizontal scroller gets first use of swipes inside its bounds.
    fn horizontal_region(&self, _page: Rect) -> Option<Rect> { None }

    /// Review one failed job, without retrying it or opening a downloaded file.
    fn show_download_issue(&mut self, _id: u64) -> bool { false }
    fn take_download_anticipation(&mut self) -> bool { false }
    /// Focus a reply only for this exact, still available history record.
    fn open_reply(&mut self, _entry_id: &str) -> bool { false }
    /// Enter the transient keyboard launcher without changing the saved search tab.
    fn resume_chat(&mut self,_cx:&mut Cx) {}
    fn full_chat(&self) -> bool { false }
    // Header reactions reuse the visible page's existing work.
    fn file_search_pending(&self) -> bool { false }
    fn music_beat(&self) -> f32 { 0. }
    /// An explicit picker may own the pointer or keyboard outside the notch.
    fn picker_open(&self) -> bool { false }
    fn launch_search(&mut self, _cx: &mut Cx) {}
    fn find_file(&mut self, _name: String, _cx: &mut Cx) {}

    /// Optional status content beside the clock, after the page refreshed its data.
    /// Return the width used, or zero to keep the date.
    fn draw_status(&self, _ui: &mut Ui, _th: &Theme, _room: Rect) -> f32 { 0.0 }

    /// The page's own height if it isn't the usual one.
    fn height(&self) -> f32 {
        PAGE_H
    }

    /// The page came into view / left it (start and stop what only matters while seen).
    fn shown(&mut self, _cx: &mut Cx) {}
    /// Jump to a named subpage, including when the page is already visible.
    fn open_section(&mut self, _name: &str, _settings: &pixo_core::settings::Settings) {}
    fn hidden(&mut self) {}
    /// An in-place restart would interrupt a transfer or a conversion.
    fn restart_blocked(&self) -> bool { false }

    /// Discard bitmaps belonging to the previous Direct2D device.
    fn release_graphics(&mut self) {}

    /// A completed native Windows drop. The receiving page decides what to do with it.
    fn drop_files(&mut self, _files: Vec<std::path::PathBuf>, _text: Option<String>) {}

    /// Consume asynchronous results on a service wake, even when the page is hidden.
    fn background(&mut self, _settings: &mut pixo_core::settings::Settings) {}
    fn running_seconds(&self) -> Option<u64> { None }
    fn outside_temperature(&self) -> Option<(i16, bool)> { None }
    fn start_timer(&mut self, _seconds:u64)->bool {false}
    fn timed_action(&mut self, _settings: &pixo_core::settings::Settings) -> Option<Cmd> { None }
}

#[cfg(test)]
mod tests {
    use super::pages::*;

    #[test]
    fn gaming_follows_hardware_in_existing_and_new_profiles() {
        for saved in [&[][..], &[0, MUSIC as i32, 5, 1, 2, 8][..]] {
            let pages = order(saved);
            let h = pages.iter().position(|&p| p == HARDWARE).unwrap();
            assert_eq!(pages[h + 1], GAMING);
        }
        // A complete saved order is authoritative, including a moved Gaming page.
        let mut custom = DEFAULT_ORDER.map(|p| p as i32);
        let g = custom.iter().position(|&p| p == GAMING as i32).unwrap();
        custom.swap(1, g);
        assert_eq!(order(&custom), custom.map(|p| p as usize));
    }

    #[test]
    fn a_saved_order_is_made_whole() {
        assert_eq!(order(&[]), DEFAULT_ORDER.to_vec());
        let o = order(&[5, 0, 99, 5, 13]);
        assert_eq!(o.len(), COUNT);
        assert_eq!(o[0], HOME);
        assert!(o.iter().position(|&p| p == 5) < o.iter().position(|&p| p == 13));
        let mut sorted = o.clone();
        sorted.sort();
        assert_eq!(sorted, (0..COUNT).collect::<Vec<_>>());
    }
}
