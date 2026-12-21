//! The PC's vitals: CPU, GPU, memory, network, drives, temperatures, strain warnings, frame rate in games.
//!
//! Everything comes from Windows' own counters and the graphics kernel: no driver, no administrator rights, no WMI.
//! `Monitor` samples on one background thread, only while asked to; `strain` turns its readings into overload
//! warnings and their log; `fps` counts a game's frames; `game` says what's a game.

mod battery;
mod cpu;
mod gpu;
mod net;
mod pdh;
mod procs;

pub mod fps;
pub mod game;
pub mod hwinfo;
pub mod monitor;
pub mod strain;
pub mod incidents;

pub use battery::Battery;
pub use cpu::{CpuSource, Memory, ThermalZone};
#[doc(hidden)]
pub use gpu::nvapi_temperature;
pub use gpu::Gpu;
pub use hwinfo::{Chip, Drive, DriveKind};
pub use monitor::{Level, Monitor, Snapshot};
pub use net::{connection_sample, Adapter, Net, Ping};
pub use procs::{end_app, process_name, process_path, App};

/// A Rust string as Windows wants it: UTF-16 with a closing zero.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Windows' text (up to its closing zero) as a Rust string.
pub(crate) fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}
