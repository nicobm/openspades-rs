//! Procedural audio.
//!
//! The project bundles no assets, so every sound is synthesized in Rust from
//! noise, oscillators, filters and envelopes. `osp-codec` can still decode
//! WAV/Opus for future free-culture sounds or user mods, but nothing is
//! required for the game to have audio.

#![forbid(unsafe_code)]

#[cfg(feature = "playback")]
pub mod device;
pub mod mixer;
pub mod spatial;
pub mod synth;

#[cfg(feature = "playback")]
pub use device::AudioEngine;
pub use mixer::Mixer;
pub use synth::{generate, SampleBuffer, Sfx};
