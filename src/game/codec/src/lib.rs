//! Pure-Rust codecs for OpenSpades.
//!
//! Replaces `pnglite.c`, `jpge.cpp`, the SDL_image reader and the TGA
//! readers/writers from the C++ tree, plus the WAV and libopusfile-based audio
//! streams. The crate intentionally has no C dependency: PNG and JPEG use
//! pure-Rust crates, TGA and WAV are implemented here, and Opus uses the
//! pure-Rust `opus-pure` codec.

#![forbid(unsafe_code)]

pub mod audio;
pub mod image;
#[cfg(feature = "opus")]
pub mod opus;
pub mod tga;
pub mod wav;

pub use audio::{decode_audio, load_audio, AudioFormat, AudioStream, SampleFormat};
pub use image::{
    decode_image, encode_image, encode_image_with_quality, load_image, save_image, ImageFormat,
    DEFAULT_JPEG_QUALITY,
};
#[cfg(feature = "opus")]
pub use opus::decode_opus;
pub use wav::decode_wav;
