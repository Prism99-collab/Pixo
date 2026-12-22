//! Two pages of the notch: Settings (the everyday switches, with "Ask Pixo" on top) and Colors (paint the notch
//! yourself). Beside them, what the shell hosts: the page bar's "All pages" sheet and the pick-a-colour loupe.

mod colors;
mod appearance;
pub mod loupe;
mod picker;
mod settings_page;
mod sections;
pub mod shape_prefs;
pub mod wheel;

pub use sections::{request_update, take_update_request};
pub use colors::{ColorsPage, PAINT_HINTS, PAINT_NAMES, PRESETS};
pub use picker::{change_pin, bar_pages, page_hidden, PagePicker};
pub use settings_page::{AskError, Asker, SettingsPage};
pub use wheel::ColorWheel;

use pixo_kit::{Cmd, Cx};

/// One "settings changed" per frame is enough, however many switches moved.
pub(crate) fn changed(cx: &mut Cx) {
    if !cx.cmds.contains(&Cmd::SettingsChanged) {
        cx.cmds.push(Cmd::SettingsChanged);
    }
}
