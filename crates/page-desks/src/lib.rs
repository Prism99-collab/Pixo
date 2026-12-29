//! Save and restore the arrangement of selected windows.
mod desktop;
mod icons;
mod thumbnails;
mod profile;
mod launch;
mod layout;
#[cfg(test)]
mod native_test;
mod shelf;
mod state;
mod ui;

pub use state::DesksPage;
