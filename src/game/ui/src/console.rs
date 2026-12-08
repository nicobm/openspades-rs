//! Console model: command line editing, scrollback output, history and
//! completion.
//!
//! The model never executes a command. [`Console::submit`] returns the text the
//! caller should execute (or send to a command interpreter), and the caller is
//! free to ignore it. Drawing uses the code-defined [`BitmapFont`] and the
//! shared bitmap primitives, just like the HUD and menus.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

/// Keys understood by the console input line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleKey {
    /// Insert a printable character.
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Up,
    Down,
    PageUp,
    PageDown,
    Tab,
    Enter,
    Escape,
}

/// A single-line text editor with a character-indexed cursor.
///
/// The cursor is a character index, not a byte offset, so editing UTF-8 input
/// never splits a code point. Control characters are ignored by
/// [`LineEditor::insert_char`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEditor {
    text: String,
    cursor: usize,
}

impl LineEditor {
    /// Creates an empty editor with the cursor at the start.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an editor containing `text`, with the cursor after the last
    /// character.
    pub fn with_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.chars().count();
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Cursor position as a character index in `0..=char_count`.
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces the text and moves the cursor to its end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.chars().count();
    }

    /// Empties the editor.
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    /// Moves the cursor to a character index, clamped to the text length.
    ///
    /// Returns whether the cursor moved.
    pub fn set_cursor(&mut self, index: usize) -> bool {
        let clamped = index.min(self.char_count());
        let changed = clamped != self.cursor;
        self.cursor = clamped;
        changed
    }

    /// Converts a character index to a byte offset, clamped to the text end.
    fn byte_index(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(offset, _)| offset)
            .unwrap_or(self.text.len())
    }

    /// Inserts a printable character at the cursor.
    ///
    /// Newlines, tabs and other control characters are rejected; returns
    /// whether anything was inserted.
    pub fn insert_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        let offset = self.byte_index(self.cursor);
        self.text.insert(offset, ch);
        self.cursor += 1;
        true
    }

    /// Inserts every printable character of `text` at the cursor.
    ///
    /// Returns how many characters were inserted.
    pub fn insert_str(&mut self, text: &str) -> usize {
        let mut inserted = 0;
        for ch in text.chars() {
            if self.insert_char(ch) {
                inserted += 1;
            }
        }
        inserted
    }

    /// Deletes the character before the cursor.
    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let end = self.byte_index(self.cursor);
        let start = self.byte_index(self.cursor - 1);
        self.text.replace_range(start..end, "");
        self.cursor -= 1;
        true
    }

    /// Deletes the character under the cursor.
    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.char_count() {
            return false;
        }
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(self.cursor + 1);
        self.text.replace_range(start..end, "");
        true
    }

    pub fn move_left(&mut self) -> bool {
        self.set_cursor(self.cursor.saturating_sub(1))
    }

    pub fn move_right(&mut self) -> bool {
        self.set_cursor(self.cursor + 1)
    }

    pub fn move_home(&mut self) -> bool {
        self.set_cursor(0)
    }

    pub fn move_end(&mut self) -> bool {
        self.set_cursor(self.char_count())
    }
}

/// One line in the console output buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub text: String,
    pub color: Color,
}

impl ConsoleLine {
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            color,
        }
    }
}

/// The console input line, output buffer and command history.
///
/// New output is appended at the bottom. [`Console::scroll_up`] moves the view
/// into the scrollback; [`Console::scroll_to_bottom`] returns to the newest
/// line. Output is capped by [`Console::max_output_lines`].
#[derive(Debug, Clone)]
pub struct Console {
    pub font: BitmapFont,
    editor: LineEditor,
    output: Vec<ConsoleLine>,
    max_output_lines: usize,
    history: Vec<String>,
    history_index: Option<usize>,
    history_draft: String,
    commands: Vec<String>,
    scroll: usize,
    /// Whether the input cursor is currently painted. [`Console::tick`] flips
    /// this while blinking is enabled.
    pub cursor_visible: bool,
    /// Set to `false` to keep the cursor permanently visible.
    pub cursor_blink: bool,
    pub cursor_blink_interval: f32,
    cursor_elapsed: f32,
    rect: Rect,
    pub panel_color: Color,
    pub border_color: Color,
    pub text_color: Color,
    pub input_color: Color,
    pub prompt_color: Color,
    pub cursor_color: Color,
}

impl Default for Console {
    fn default() -> Self {
        Self::new()
    }
}

impl Console {
    pub fn new() -> Self {
        Self {
            font: BitmapFont::new(),
            editor: LineEditor::new(),
            output: Vec::new(),
            max_output_lines: 1000,
            history: Vec::new(),
            history_index: None,
            history_draft: String::new(),
            commands: Vec::new(),
            scroll: 0,
            cursor_visible: true,
            cursor_blink: true,
            cursor_blink_interval: 0.5,
            cursor_elapsed: 0.0,
            rect: Rect::ZERO,
            panel_color: Color::rgba(0, 0, 0, 220),
            border_color: Color::rgba(150, 150, 150, 200),
            text_color: Color::rgb(225, 225, 225),
            input_color: Color::WHITE,
            prompt_color: Color::YELLOW,
            cursor_color: Color::WHITE,
        }
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    pub fn with_commands<S, I>(mut self, commands: I) -> Self
    where
        S: Into<String>,
        I: IntoIterator<Item = S>,
    {
        self.set_commands(commands);
        self
    }

    pub fn with_max_output_lines(mut self, max_lines: usize) -> Self {
        self.set_max_output_lines(max_lines);
        self
    }

    // ------------------------------------------------------------------
    // Input line
    // ------------------------------------------------------------------

    pub fn editor(&self) -> &LineEditor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut LineEditor {
        &mut self.editor
    }

    pub fn input_text(&self) -> &str {
        self.editor.text()
    }

    pub fn cursor(&self) -> usize {
        self.editor.cursor()
    }

    pub fn insert_char(&mut self, ch: char) -> bool {
        let changed = self.editor.insert_char(ch);
        if changed {
            self.reset_blink();
        }
        changed
    }

    pub fn backspace(&mut self) -> bool {
        let changed = self.editor.backspace();
        if changed {
            self.reset_blink();
        }
        changed
    }

    pub fn delete(&mut self) -> bool {
        let changed = self.editor.delete();
        if changed {
            self.reset_blink();
        }
        changed
    }

    pub fn move_left(&mut self) -> bool {
        self.editor.move_left()
    }

    pub fn move_right(&mut self) -> bool {
        self.editor.move_right()
    }

    pub fn move_home(&mut self) -> bool {
        self.editor.move_home()
    }

    pub fn move_end(&mut self) -> bool {
        self.editor.move_end()
    }

    /// Clears the input line and drops any pending history navigation.
    pub fn clear_input(&mut self) {
        self.editor.clear();
        self.history_index = None;
        self.history_draft.clear();
        self.reset_blink();
    }

    // ------------------------------------------------------------------
    // Output log
    // ------------------------------------------------------------------

    pub fn output(&self) -> &[ConsoleLine] {
        &self.output
    }

    pub fn push_output(&mut self, text: impl Into<String>) {
        self.push_output_colored(text, self.text_color);
    }

    pub fn push_output_colored(&mut self, text: impl Into<String>, color: Color) {
        let text = single_line(&text.into());
        self.output.push(ConsoleLine::new(text, color));
        self.enforce_output_limit();
        if self.scroll > 0 {
            self.scroll = (self.scroll + 1).min(self.max_scroll());
        }
    }

    pub fn clear_output(&mut self) {
        self.output.clear();
        self.scroll = 0;
    }

    pub fn max_output_lines(&self) -> usize {
        self.max_output_lines
    }

    /// Sets the output cap and immediately discards the oldest lines past it.
    pub fn set_max_output_lines(&mut self, max_lines: usize) {
        self.max_output_lines = max_lines.max(1);
        self.enforce_output_limit();
        self.scroll = self.scroll.min(self.max_scroll());
    }

    fn enforce_output_limit(&mut self) {
        if self.output.len() > self.max_output_lines {
            let excess = self.output.len() - self.max_output_lines;
            self.output.drain(0..excess);
        }
    }

    /// Number of output lines the view is scrolled up from the bottom.
    pub fn scroll_offset(&self) -> usize {
        self.scroll
    }

    fn max_scroll(&self) -> usize {
        self.output.len().saturating_sub(1)
    }

    /// Scrolls `lines` older lines into view.
    pub fn scroll_up(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_add(lines).min(self.max_scroll());
    }

    /// Scrolls `lines` lines towards the newest output.
    pub fn scroll_down(&mut self, lines: usize) {
        self.scroll = self.scroll.saturating_sub(lines);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll = 0;
    }

    // ------------------------------------------------------------------
    // History
    // ------------------------------------------------------------------

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// `Some(index)` while the input line is showing a history entry.
    pub fn history_index(&self) -> Option<usize> {
        self.history_index
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_index = None;
        self.history_draft.clear();
    }

    /// Replaces the input with the previous history entry.
    ///
    /// The line being edited before the first `Up` is kept as a draft and
    /// restored when navigating past the newest entry.
    pub fn history_up(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        let target = match self.history_index {
            None => {
                self.history_draft = self.editor.text().to_owned();
                self.history.len() - 1
            }
            Some(0) => return false,
            Some(index) => index - 1,
        };
        self.history_index = Some(target);
        self.editor.set_text(self.history[target].clone());
        self.reset_blink();
        true
    }

    /// Moves towards newer history entries, restoring the draft after the
    /// newest entry.
    pub fn history_down(&mut self) -> bool {
        let Some(index) = self.history_index else {
            return false;
        };
        if index + 1 < self.history.len() {
            let target = index + 1;
            self.history_index = Some(target);
            self.editor.set_text(self.history[target].clone());
        } else {
            self.history_index = None;
            self.editor
                .set_text(std::mem::take(&mut self.history_draft));
        }
        self.reset_blink();
        true
    }

    // ------------------------------------------------------------------
    // Completion
    // ------------------------------------------------------------------

    pub fn commands(&self) -> &[String] {
        &self.commands
    }

    pub fn set_commands<S, I>(&mut self, commands: I)
    where
        S: Into<String>,
        I: IntoIterator<Item = S>,
    {
        self.commands = commands.into_iter().map(Into::into).collect();
    }

    /// Adds a completion candidate, ignoring duplicates.
    pub fn add_command(&mut self, command: impl Into<String>) {
        let command = command.into();
        if !command.is_empty() && !self.commands.iter().any(|item| item == &command) {
            self.commands.push(command);
        }
    }

    /// The command token being completed: everything before the first
    /// whitespace.
    pub fn completion_prefix(&self) -> &str {
        let text = self.editor.text();
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        &text[..end]
    }

    /// Completion candidates whose name starts with the current prefix.
    ///
    /// Matching is ASCII case-insensitive, mirroring the original console's
    /// behaviour. Candidates keep their configured order.
    pub fn completion_candidates(&self) -> Vec<&str> {
        let prefix = self.completion_prefix();
        self.commands
            .iter()
            .filter(|command| starts_with_ascii_case_insensitive(command, prefix))
            .map(String::as_str)
            .collect()
    }

    /// Applies a completion to the command token.
    ///
    /// A single candidate replaces the token. With several candidates the
    /// editor is extended to their longest common prefix. Returns whether the
    /// text changed. Completion only applies while the cursor is inside the
    /// first token.
    pub fn complete(&mut self) -> bool {
        let text = self.editor.text().to_owned();
        let token_end = text.find(char::is_whitespace).unwrap_or(text.len());
        let prefix_chars = text[..token_end].chars().count();
        if self.editor.cursor() > prefix_chars {
            return false;
        }

        let replacement = {
            let candidates = self.completion_candidates();
            if candidates.is_empty() {
                return false;
            }
            if candidates.len() == 1 {
                candidates[0].to_owned()
            } else {
                common_prefix(&candidates)
            }
        };

        let current_prefix = &text[..token_end];
        if replacement.chars().count() <= current_prefix.chars().count() {
            return false;
        }

        let rest = &text[token_end..];
        self.editor.set_text(format!("{replacement}{rest}"));
        self.editor.set_cursor(replacement.chars().count());
        self.reset_blink();
        true
    }

    // ------------------------------------------------------------------
    // Submission
    // ------------------------------------------------------------------

    /// Returns the trimmed command line and records it in history.
    ///
    /// The input line is cleared. Nothing is executed and an empty line
    /// returns an empty string, so callers can ignore whitespace-only input.
    pub fn submit(&mut self) -> String {
        let command = self.editor.text().trim().to_owned();
        if command.is_empty() {
            return String::new();
        }
        self.history.push(command.clone());
        self.history_index = None;
        self.history_draft.clear();
        self.editor.clear();
        self.scroll_to_bottom();
        self.reset_blink();
        command
    }

    // ------------------------------------------------------------------
    // Key handling and animation
    // ------------------------------------------------------------------

    /// Handles a key. Returns `Some(command)` when Enter submits a non-empty
    /// line; every other key returns `None`.
    pub fn handle_key(&mut self, key: ConsoleKey) -> Option<String> {
        match key {
            ConsoleKey::Char(ch) => {
                self.insert_char(ch);
                None
            }
            ConsoleKey::Backspace => {
                self.backspace();
                None
            }
            ConsoleKey::Delete => {
                self.delete();
                None
            }
            ConsoleKey::Left => {
                self.move_left();
                None
            }
            ConsoleKey::Right => {
                self.move_right();
                None
            }
            ConsoleKey::Home => {
                self.move_home();
                None
            }
            ConsoleKey::End => {
                self.move_end();
                None
            }
            ConsoleKey::Up => {
                self.history_up();
                None
            }
            ConsoleKey::Down => {
                self.history_down();
                None
            }
            ConsoleKey::PageUp => {
                self.scroll_up(5);
                None
            }
            ConsoleKey::PageDown => {
                self.scroll_down(5);
                None
            }
            ConsoleKey::Tab => {
                self.complete();
                None
            }
            ConsoleKey::Enter => {
                let command = self.submit();
                if command.is_empty() {
                    None
                } else {
                    Some(command)
                }
            }
            ConsoleKey::Escape => {
                self.clear_input();
                None
            }
        }
    }

    /// Advances the cursor blink timer.
    pub fn tick(&mut self, delta_seconds: f32) {
        if !self.cursor_blink {
            self.cursor_visible = true;
            return;
        }
        let interval = self.cursor_blink_interval.max(0.01);
        self.cursor_elapsed += delta_seconds.max(0.0);
        while self.cursor_elapsed >= interval {
            self.cursor_elapsed -= interval;
            self.cursor_visible = !self.cursor_visible;
        }
    }

    fn reset_blink(&mut self) {
        self.cursor_visible = true;
        self.cursor_elapsed = 0.0;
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

    /// Paints the console.
    ///
    /// Uses the rectangle passed to [`Console::layout`]; when that is empty the
    /// console occupies the top 40% of the bitmap, matching the original
    /// ConsoleWindow. Output is clipped to the panel by truncation and the
    /// cursor is drawn at the input line's character position.
    pub fn draw(&self, bitmap: &mut Bitmap) {
        let rect = if self.rect.is_empty() {
            let height = (bitmap.height() as i32 * 2 / 5).max(1);
            Rect::new(0, 0, bitmap.width() as i32, height)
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
        let input_y = inner.bottom() - glyph_height;
        let output_bottom = input_y - 4;
        let max_visible = (((output_bottom - inner.y).max(0)) / line_height) as usize;

        let total = self.output.len();
        let bottom = total.saturating_sub(self.scroll);
        let visible = max_visible.min(bottom);
        let start = bottom - visible;
        let mut y = output_bottom - visible as i32 * line_height;
        for line in &self.output[start..bottom] {
            let text = fit_text(&self.font, &line.text, inner.width.max(0) as usize);
            self.font.draw_text(bitmap, inner.x, y, text, line.color);
            y += line_height;
        }

        draw::fill_rect(
            bitmap,
            Rect::new(inner.x, input_y - 2, inner.width, 1),
            self.border_color.fade(0.5),
        );

        let prompt = ">";
        self.font
            .draw_text(bitmap, inner.x, input_y, prompt, self.prompt_color);
        let prompt_width = self.font.measure_text(prompt).0 as i32;
        let text_x = inner.x + prompt_width + 4;
        draw_line_editor(
            bitmap,
            &self.font,
            text_x,
            input_y,
            inner.right() - text_x,
            &self.editor,
            self.input_color,
            self.cursor_color,
            self.cursor_visible,
        );
    }
}

// ----------------------------------------------------------------------
// Shared text helpers (also used by the chat model)
// ----------------------------------------------------------------------

/// Replaces line breaks and tabs with spaces so a model line is always drawn
/// as one row.
pub(crate) fn single_line(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect()
}

/// Returns at most `max_width / advance` characters of `text`.
pub(crate) fn fit_text<'a>(font: &BitmapFont, text: &'a str, max_width: usize) -> &'a str {
    let advance = font.advance();
    if advance == 0 {
        return text;
    }
    let max_chars = max_width / advance;
    let mut end = text.len();
    for (index, (offset, _)) in text.char_indices().enumerate() {
        if index == max_chars {
            end = offset;
            break;
        }
    }
    &text[..end]
}

/// Draws a [`LineEditor`] at `(x, y)`, clipping horizontally around the
/// cursor and drawing a block cursor. `show_cursor` allows the caller to blink
/// the caret.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_line_editor(
    bitmap: &mut Bitmap,
    font: &BitmapFont,
    x: i32,
    y: i32,
    max_width: i32,
    editor: &LineEditor,
    text_color: Color,
    cursor_color: Color,
    show_cursor: bool,
) {
    let advance = font.advance();
    if advance == 0 {
        return;
    }
    let max_chars = (max_width.max(0) as usize) / advance;
    let total = editor.char_count();
    let start = if max_chars == 0 || total <= max_chars {
        0
    } else {
        editor
            .cursor()
            .saturating_sub(max_chars.saturating_sub(1))
            .min(total - max_chars)
    };
    let visible: String = editor.text().chars().skip(start).take(max_chars).collect();
    font.draw_text(bitmap, x, y, &visible, text_color);

    if show_cursor {
        let cursor_offset = editor.cursor().saturating_sub(start).min(max_chars);
        let cursor_x = x.saturating_add((cursor_offset * advance) as i32);
        draw::fill_rect(
            bitmap,
            Rect::new(cursor_x, y, font.scale() as i32, font.glyph_height() as i32),
            cursor_color,
        );
    }
}

fn starts_with_ascii_case_insensitive(value: &str, prefix: &str) -> bool {
    value.len() >= prefix.len()
        && value.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Longest common prefix of `items`, using the first item's capitalisation.
fn common_prefix(items: &[&str]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let first_chars: Vec<char> = first.chars().collect();
    let mut length = first_chars.len();
    for item in &items[1..] {
        let item_chars: Vec<char> = item.chars().collect();
        let mut index = 0;
        while index < length
            && index < item_chars.len()
            && first_chars[index].eq_ignore_ascii_case(&item_chars[index])
        {
            index += 1;
        }
        length = index;
        if length == 0 {
            return String::new();
        }
    }
    first_chars[..length].iter().collect()
}
