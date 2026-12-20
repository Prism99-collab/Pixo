//! Sound devices, volumes, every app's own volume, live levels, the mic check.
//!
//! One background thread (`pixo-audio`, COM MTA) owns every Core Audio object and hears every change from
//! Windows (endpoint volume callbacks, device notifications, session events). The UI reads a ready-made
//! [`Snapshot`] and is woken when it changed; nothing here polls. The level meters are the one thing read
//! on demand: [`Audio::peaks`], [`Audio::mic_peak`], [`Audio::app_peak`], called only while bars are drawn.

pub mod audio;
pub mod mic;

mod com;
mod worker;

pub use audio::{App, Audio, Device, Snapshot};
pub use mic::{MicCheck, Phase, Verdict, VoiceGate};
