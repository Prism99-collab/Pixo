//! Pixo's own sounds: interface sounds, alert sounds, the face's synthesized voice.
//!
//! [`sound`] is what the app calls (also re-exported here: `pixo_sound::play("Tap")`). Under it: `engine`, one
//! audio thread on WASAPI that exists only while sound is needed; `mixer`, the voices added together in the
//! device's format; `synth` and `voice` (the face's), the sounds made in code; `wav`, the embedded recordings read in place.

mod engine;
mod mixer;
mod ripple;
pub mod sound;
mod synth;
mod voice;
mod wav;

pub use sound::*;
