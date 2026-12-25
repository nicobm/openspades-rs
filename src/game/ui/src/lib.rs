//! Pure-Rust OpenSpades user interface.
//!
//! This crate replaces the original AngelScript UI. It bundles no assets: the
//! font glyphs are defined in [`font`], and every widget, HUD element and menu
//! is drawn procedurally into an [`osp_core::bitmap::Bitmap`]. Rendering the
//! bitmap to the window is the renderer's job; nothing here depends on wgpu or
//! on files at run time.

#![forbid(unsafe_code)]

mod draw;

pub mod chat;
pub mod console;
pub mod damage;
pub mod font;
pub mod hud;
pub mod keybinds;
pub mod locale;
pub mod menu;
pub mod preferences;
pub mod scoreboard;
pub mod server_list;
pub mod view;

pub use chat::{ChatKind, ChatLog, ChatMessage};
pub use console::{Console, ConsoleKey, ConsoleLine, LineEditor};
pub use damage::DamageFeedback;
pub use font::{BitmapFont, draw_text, measure_text};
pub use hud::{ChatLine, Hud, ScoreEntry, Team};
pub use keybinds::{BindAction, KeyBindings};
pub use locale::{Locale, UiText};
pub use menu::{Menu, MenuAction, MenuItem, MenuKey};
pub use preferences::{PreferenceCategory, PreferenceItem, PreferenceKind, Preferences};
pub use scoreboard::{ScoreRow, Scoreboard, ScoreboardTeam};
pub use server_list::{ServerEntry, ServerList};
pub use view::{Align, Button, Color, Container, Label, Panel, Rect, VerticalList, View};
