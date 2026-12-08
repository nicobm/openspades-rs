//! Pure-Rust OpenSpades user interface.
//!
//! This crate replaces the original AngelScript UI. It bundles no assets: the
//! font glyphs are defined in [`font`], and every widget, HUD element and menu
//! is drawn procedurally into an [`osp_core::bitmap::Bitmap`]. Rendering the
//! bitmap to the window is the renderer's job; nothing here depends on wgpu or
//! on files at run time.

mod draw;

pub mod font;
pub mod hud;
pub mod menu;
pub mod view;

pub use font::{BitmapFont, draw_text, measure_text};
pub use hud::{ChatLine, Hud, ScoreEntry, Team};
pub use menu::{Menu, MenuAction, MenuItem, MenuKey};
pub use view::{Align, Button, Color, Container, Label, Panel, Rect, VerticalList, View};
