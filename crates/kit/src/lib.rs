//! What every page of the notch is built from: the themes and the controls drawn in them.

pub mod controls;
pub mod companion;
pub mod page;
pub mod motion;
mod neon_slider;
pub use neon_slider::{neon_fader, neon_level};
pub mod theme;
pub mod widgets;

pub use controls::*;
pub use page::{pages, Cmd, Cx, Page, PAGE_H, PAGE_INSET, PAGE_W};
pub use theme::{sys, Family, Theme};
pub use widgets::*;
