//! Chat log and chat input line.
//!
//! Messages carry a caller-provided timestamp in seconds. The log itself has no
//! clock: fading and expiry are computed on demand with the `now` argument to
//! [`ChatLog::alpha`], [`ChatLog::prune`] and [`ChatLog::draw`]. This keeps the
//! model deterministic and easy to drive from the client's game time.

use osp_core::bitmap::Bitmap;

use crate::console::{ConsoleKey, LineEditor, draw_line_editor, fit_text, single_line};
use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

/// The origin of a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatKind {
    /// Public chat visible to every player.
    Global,
    /// Chat restricted to the sender's team.
    Team,
    /// Client or server notices.
    System,
}

impl ChatKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "GLOBAL",
            Self::Team => "TEAM",
            Self::System => "SYSTEM",
        }
    }

    /// Default colour for the kind. [`ChatLog`] exposes overridable fields.
    pub const fn color(self) -> Color {
        match self {
            Self::Global => Color::rgb(235, 235, 235),
            Self::Team => Color::rgb(120, 215, 140),
            Self::System => Color::rgb(245, 210, 120),
        }
    }
}

/// One chat message with its kind, sender and timestamp.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub kind: ChatKind,
    pub sender: String,
    pub text: String,
    /// Caller-provided time in seconds.
    pub timestamp: f32,
}

impl ChatMessage {
    /// Creates a message. Line breaks and tabs in `text` become spaces.
    pub fn new(
        kind: ChatKind,
        sender: impl Into<String>,
        text: impl Into<String>,
        timestamp: f32,
    ) -> Self {
        Self {
            kind,
            sender: single_line(&sender.into()),
            text: single_line(&text.into()),
            timestamp,
        }
    }

    /// Age in seconds at `now`; never negative, so an out-of-order message is
    /// treated as brand new.
    pub fn age(&self, now: f32) -> f32 {
        (now - self.timestamp).max(0.0)
    }

    /// The message as one rendered row, `sender: text` or just `text`.
    pub fn display_text(&self) -> String {
        if self.sender.is_empty() {
            self.text.clone()
        } else {
            format!("{}: {}", self.sender, self.text)
        }
    }
}

/// Formats an absolute timestamp as `[MM:SS]`.
pub fn format_timestamp(seconds: f32) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds as u32
    } else {
        0
    };
    format!("[{:02}:{:02}]", total / 60, total % 60)
}

/// A bounded, fading chat log with an optional input line.
#[derive(Debug, Clone)]
pub struct ChatLog {
    pub font: BitmapFont,
    messages: Vec<ChatMessage>,
    max_lines: usize,
    /// Age in seconds before a message starts fading.
    pub fade_after: f32,
    /// Seconds from the start of the fade until the message is invisible.
    pub fade_duration: f32,
    /// Maximum number of rows drawn at once.
    pub max_visible_lines: usize,
    /// Prefix each row with its `[MM:SS]` timestamp.
    pub show_timestamps: bool,
    input: Option<LineEditor>,
    input_kind: ChatKind,
    rect: Rect,
    pub panel_color: Color,
    pub border_color: Color,
    pub global_color: Color,
    pub team_color: Color,
    pub system_color: Color,
    pub input_color: Color,
    pub cursor_color: Color,
}

impl Default for ChatLog {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatLog {
    pub fn new() -> Self {
        Self {
            font: BitmapFont::new(),
            messages: Vec::new(),
            max_lines: 100,
            fade_after: 10.0,
            fade_duration: 5.0,
            max_visible_lines: 8,
            show_timestamps: false,
            input: None,
            input_kind: ChatKind::Global,
            rect: Rect::ZERO,
            panel_color: Color::rgba(0, 0, 0, 180),
            border_color: Color::rgba(150, 150, 150, 160),
            global_color: ChatKind::Global.color(),
            team_color: ChatKind::Team.color(),
            system_color: ChatKind::System.color(),
            input_color: Color::WHITE,
            cursor_color: Color::WHITE,
        }
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    pub fn with_fade(mut self, fade_after: f32, fade_duration: f32) -> Self {
        self.fade_after = fade_after.max(0.0);
        self.fade_duration = fade_duration.max(0.0);
        self
    }

    pub fn with_max_lines(mut self, max_lines: usize) -> Self {
        self.set_max_lines(max_lines);
        self
    }

    // ------------------------------------------------------------------
    // Messages
    // ------------------------------------------------------------------

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn max_lines(&self) -> usize {
        self.max_lines
    }

    /// Sets the message cap and immediately discards the oldest messages.
    pub fn set_max_lines(&mut self, max_lines: usize) {
        self.max_lines = max_lines.max(1);
        self.enforce_max_lines();
    }

    pub fn clear(&mut self) {
        self.messages.clear();
    }

    /// Appends a message and enforces the line cap.
    pub fn push(
        &mut self,
        kind: ChatKind,
        sender: impl Into<String>,
        text: impl Into<String>,
        timestamp: f32,
    ) {
        self.messages
            .push(ChatMessage::new(kind, sender, text, timestamp));
        self.enforce_max_lines();
    }

    pub fn push_global(
        &mut self,
        sender: impl Into<String>,
        text: impl Into<String>,
        timestamp: f32,
    ) {
        self.push(ChatKind::Global, sender, text, timestamp);
    }

    pub fn push_team(
        &mut self,
        sender: impl Into<String>,
        text: impl Into<String>,
        timestamp: f32,
    ) {
        self.push(ChatKind::Team, sender, text, timestamp);
    }

    pub fn push_system(&mut self, text: impl Into<String>, timestamp: f32) {
        self.push(ChatKind::System, "", text, timestamp);
    }

    fn enforce_max_lines(&mut self) {
        if self.messages.len() > self.max_lines {
            let excess = self.messages.len() - self.max_lines;
            self.messages.drain(0..excess);
        }
    }

    /// Fade factor in `0.0..=1.0` for a message at `now`.
    ///
    /// A message is fully opaque until `fade_after` seconds, then fades linearly
    /// to zero over `fade_duration` seconds.
    pub fn message_alpha(&self, message: &ChatMessage, now: f32) -> f32 {
        let age = message.age(now);
        let fade_after = self.safe_fade_after();
        let fade_duration = self.safe_fade_duration();
        if age <= fade_after {
            1.0
        } else if fade_duration <= 0.0 {
            0.0
        } else {
            (1.0 - (age - fade_after) / fade_duration).clamp(0.0, 1.0)
        }
    }

    fn safe_fade_after(&self) -> f32 {
        if self.fade_after.is_finite() {
            self.fade_after.max(0.0)
        } else {
            0.0
        }
    }

    fn safe_fade_duration(&self) -> f32 {
        if self.fade_duration.is_finite() {
            self.fade_duration.max(0.0)
        } else {
            0.0
        }
    }

    /// Fade factor for the message at `index`, or `None` if out of range.
    pub fn alpha(&self, index: usize, now: f32) -> Option<f32> {
        self.messages
            .get(index)
            .map(|message| self.message_alpha(message, now))
    }

    /// Whether the message at `index` has fully faded, or `None` if out of
    /// range.
    pub fn is_expired(&self, index: usize, now: f32) -> Option<bool> {
        self.messages
            .get(index)
            .map(|message| self.message_alpha(message, now) <= 0.0)
    }

    /// Drops fully faded messages and enforces the line cap.
    pub fn prune(&mut self, now: f32) {
        let fade_after = self.safe_fade_after();
        let fade_duration = self.safe_fade_duration();
        self.messages.retain(|message| {
            let age = message.age(now);
            age <= fade_after + fade_duration
        });
        self.enforce_max_lines();
    }

    pub fn color_for(&self, kind: ChatKind) -> Color {
        match kind {
            ChatKind::Global => self.global_color,
            ChatKind::Team => self.team_color,
            ChatKind::System => self.system_color,
        }
    }

    // ------------------------------------------------------------------
    // Input line
    // ------------------------------------------------------------------

    /// Opens the input line for global or team chat.
    ///
    /// [`ChatKind::System`] is not a valid outgoing channel and is treated as
    /// [`ChatKind::Global`].
    pub fn open_input(&mut self, kind: ChatKind) {
        self.input_kind = match kind {
            ChatKind::Team => ChatKind::Team,
            ChatKind::Global | ChatKind::System => ChatKind::Global,
        };
        self.input = Some(LineEditor::new());
    }

    /// Opens the input line with existing text, for example after a key that
    /// prefilled a command.
    pub fn open_input_with(&mut self, kind: ChatKind, text: impl Into<String>) {
        self.open_input(kind);
        if let Some(editor) = self.input.as_mut() {
            editor.set_text(text);
        }
    }

    pub fn close_input(&mut self) {
        self.input = None;
    }

    pub fn is_input_open(&self) -> bool {
        self.input.is_some()
    }

    /// The channel the open input line targets.
    pub fn input_kind(&self) -> Option<ChatKind> {
        self.input.as_ref().map(|_| self.input_kind)
    }

    pub fn input(&self) -> Option<&LineEditor> {
        self.input.as_ref()
    }

    pub fn input_mut(&mut self) -> Option<&mut LineEditor> {
        self.input.as_mut()
    }

    pub fn input_text(&self) -> Option<&str> {
        self.input.as_ref().map(LineEditor::text)
    }

    /// Submits the input line. Returns the channel and trimmed text and closes
    /// the input line. Empty text returns `None`.
    pub fn submit_input(&mut self) -> Option<(ChatKind, String)> {
        let text = self.input.as_ref()?.text().trim().to_owned();
        let kind = self.input_kind;
        self.input = None;
        if text.is_empty() {
            None
        } else {
            Some((kind, text))
        }
    }

    /// Cancels and closes the input line.
    pub fn cancel_input(&mut self) {
        self.input = None;
    }

    /// Handles a key for the input line.
    ///
    /// Enter returns the submitted channel and text; Escape closes the input;
    /// Up/Down/Tab are ignored because chat has no command history. Returns
    /// `None` when no input line is open.
    pub fn handle_input_key(&mut self, key: ConsoleKey) -> Option<(ChatKind, String)> {
        let _ = self.input.as_ref()?;
        match key {
            ConsoleKey::Char(ch) => {
                if let Some(editor) = self.input.as_mut() {
                    editor.insert_char(ch);
                }
                None
            }
            ConsoleKey::Backspace => {
                if let Some(editor) = self.input.as_mut() {
                    editor.backspace();
                }
                None
            }
            ConsoleKey::Delete => {
                if let Some(editor) = self.input.as_mut() {
                    editor.delete();
                }
                None
            }
            ConsoleKey::Left => {
                if let Some(editor) = self.input.as_mut() {
                    editor.move_left();
                }
                None
            }
            ConsoleKey::Right => {
                if let Some(editor) = self.input.as_mut() {
                    editor.move_right();
                }
                None
            }
            ConsoleKey::Home => {
                if let Some(editor) = self.input.as_mut() {
                    editor.move_home();
                }
                None
            }
            ConsoleKey::End => {
                if let Some(editor) = self.input.as_mut() {
                    editor.move_end();
                }
                None
            }
            ConsoleKey::Enter => self.submit_input(),
            ConsoleKey::Escape => {
                self.cancel_input();
                None
            }
            ConsoleKey::Up
            | ConsoleKey::Down
            | ConsoleKey::PageUp
            | ConsoleKey::PageDown
            | ConsoleKey::Tab => None,
        }
    }

    // ------------------------------------------------------------------
    // Drawing
    // ------------------------------------------------------------------

    pub fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Paints the log and input line.
    ///
    /// Uses the rectangle passed to [`ChatLog::layout`], or a bottom-left panel
    /// when none is set. Newest messages sit at the bottom; messages are faded
    /// using `now`, and up to [`ChatLog::max_visible_lines`] rows are drawn.
    pub fn draw(&self, bitmap: &mut Bitmap, now: f32) {
        let rect = if self.rect.is_empty() {
            let width = (bitmap.width() as i32 - 20).clamp(1, 420);
            let height = (bitmap.height() as i32 - 20).clamp(1, 150);
            Rect::new(
                10,
                (bitmap.height() as i32 - height - 10).max(0),
                width,
                height,
            )
        } else {
            self.rect
        };
        if rect.is_empty() {
            return;
        }

        draw::fill_rect(bitmap, rect, self.panel_color);
        draw::stroke_rect(bitmap, rect, self.border_color, 1);

        let inner = rect.inset(6);
        if inner.is_empty() {
            return;
        }
        let line_height = self.font.line_height() as i32;
        let glyph_height = self.font.glyph_height() as i32;

        let input_open = self.input.is_some();
        let input_height = if input_open { line_height + 2 } else { 0 };
        let content_bottom = inner.bottom() - input_height;
        let max_visible = (((content_bottom - inner.y).max(0)) / line_height) as usize;
        let max_visible = max_visible.min(self.max_visible_lines.max(1));

        let mut y = content_bottom - line_height;
        let mut drawn = 0;
        for index in (0..self.messages.len()).rev() {
            if drawn >= max_visible {
                break;
            }
            let alpha = self.alpha(index, now).unwrap_or(0.0);
            if alpha <= 0.0 {
                continue;
            }
            let message = &self.messages[index];
            let mut text = message.display_text();
            if self.show_timestamps {
                text = format!("{} {}", format_timestamp(message.timestamp), text);
            }
            let text = fit_text(&self.font, &text, inner.width.max(0) as usize);
            let color = self.color_for(message.kind).fade(alpha);
            self.font.draw_text(bitmap, inner.x, y, text, color);
            y -= line_height;
            drawn += 1;
        }

        if let Some(editor) = &self.input {
            let input_y = inner.bottom() - glyph_height;
            draw::fill_rect(
                bitmap,
                Rect::new(inner.x, input_y - 3, inner.width, 1),
                self.border_color.fade(0.5),
            );
            let prompt = match self.input_kind {
                ChatKind::Team => "TEAM>",
                ChatKind::Global | ChatKind::System => ">",
            };
            let prompt_color = self.color_for(self.input_kind);
            self.font
                .draw_text(bitmap, inner.x, input_y, prompt, prompt_color);
            let prompt_width = self.font.measure_text(prompt).0 as i32;
            let text_x = inner.x + prompt_width + 4;
            draw_line_editor(
                bitmap,
                &self.font,
                text_x,
                input_y,
                inner.right() - text_x,
                editor,
                self.input_color,
                self.cursor_color,
                true,
            );
        }
    }
}
