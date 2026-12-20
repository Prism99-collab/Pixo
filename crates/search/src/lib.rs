//! The search's engine: plain-language commands, the app and file index, quick answers, the converter.

pub mod answers;
pub mod browser;
pub mod command_scope;
pub mod converter;
pub mod downloads;
pub mod engine;
pub mod file_index;
pub mod files;
pub mod fold;
pub mod google;
pub mod icons;
pub mod intent;
pub mod launcher;
pub mod search_filter;
pub mod win_search;

mod date;
mod num;
mod rx;
mod shell;
mod sqlite;
mod watch;
