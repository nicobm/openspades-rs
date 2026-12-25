//! OpenSpades core crate.
//!
//! This crate is a faithful Rust translation of `Sources/Core` from the
//! original C++ OpenSpades project. It is the foundation every other crate of
//! the Rust port builds on.

#![forbid(unsafe_code)]

pub mod bitmap;
pub mod cp437;
pub mod cpuid;
pub mod debug;
pub mod deflate;
pub mod dispatch;
pub mod error;
pub mod exception;
pub mod fs;
pub mod i18n;
pub mod math;
pub mod server_address;
pub mod settings;
pub mod settingset;
pub mod stream;
pub mod stopwatch;
pub mod strings;
pub mod thread;
pub mod sync;
pub mod version;
pub mod voxel;
pub mod zip_fs;

pub use error::{CoreError, CoreResult};
pub use zip_fs::ZipFileSystem;
