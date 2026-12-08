//! The in-game HUD model.
//!
//! Everything is drawn into an [`osp_core::bitmap::Bitmap`] with primitives and
//! the code-defined font. The renderer only has to upload the resulting bitmap
//! (or copy the drawn region) to a window-sized texture.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

const MARGIN: i32 = 10;
const HEALTH_BAR_WIDTH: i32 = 110;
const HEALTH_BAR_HEIGHT: i32 = 6;
const MAX_CHAT_LINES: usize = 6;
const MAX_SCORE_ROWS: usize = 12;

/// A team shown in the scoreboard and used for team colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Team {
    Blue,
    Green,
    Red,
    Neutral,
}

impl Team {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Blue => "BLUE",
            Self::Green => "GREEN",
            Self::Red => "RED",
            Self::Neutral => "SPEC",
        }
    }

    pub const fn color(self) -> Color {
        match self {
            Self::Blue => Color::rgb(90, 150, 245),
            Self::Green => Color::rgb(95, 210, 120),
            Self::Red => Color::rgb(235, 90, 90),
            Self::Neutral => Color::rgb(190, 190, 190),
        }
    }
}

/// One line of chat, with a time-based alpha fade.
#[derive(Debug, Clone)]
pub struct ChatLine {
    pub text: String,
    pub color: Color,
    pub age: f32,
    pub ttl: f32,
}

impl ChatLine {
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            color,
            age: 0.0,
            ttl: 8.0,
        }
    }

    pub fn with_ttl(mut self, ttl: f32) -> Self {
        self.ttl = ttl.max(0.0);
        self
    }

    /// Fade factor in `0.0..=1.0`; 1 is fully opaque and 0 is invisible.
    pub fn alpha(&self) -> f32 {
        if self.ttl <= 0.0 {
            return 0.0;
        }
        (1.0 - self.age / self.ttl).clamp(0.0, 1.0)
    }

    pub fn is_expired(&self) -> bool {
        self.age >= self.ttl
    }
}

/// A scoreboard row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreEntry {
    pub team: Team,
    pub name: String,
    pub kills: u32,
}

impl ScoreEntry {
    pub fn new(team: Team, name: impl Into<String>, kills: u32) -> Self {
        Self {
            team,
            name: name.into(),
            kills,
        }
    }
}

/// The complete HUD state and its painter.
#[derive(Debug, Clone)]
pub struct Hud {
    pub font: BitmapFont,
    pub health: i32,
    pub max_health: i32,
    pub clip: u32,
    pub stock: u32,
    pub blocks: u32,
    pub grenades: u32,
    pub alive: bool,
    pub scoreboard_visible: bool,
    pub chat: Vec<ChatLine>,
    pub scores: Vec<ScoreEntry>,
    pub accent: Color,
    pub panel: Color,
    pub text: Color,
    pub healthy: Color,
    pub warning: Color,
    pub critical: Color,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            font: BitmapFont::new(),
            health: 100,
            max_health: 100,
            clip: 30,
            stock: 90,
            blocks: 50,
            grenades: 3,
            alive: true,
            scoreboard_visible: false,
            chat: Vec::new(),
            scores: Vec::new(),
            accent: Color::rgb(240, 220, 120),
            panel: Color::rgba(8, 12, 18, 225),
            text: Color::WHITE,
            healthy: Color::rgb(120, 225, 130),
            warning: Color::rgb(245, 210, 90),
            critical: Color::rgb(235, 75, 75),
        }
    }
}

impl Hud {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    /// Advances chat fade timers and removes expired lines.
    pub fn tick(&mut self, delta_seconds: f32) {
        let delta = delta_seconds.max(0.0);
        for line in &mut self.chat {
            line.age += delta;
        }
        self.chat.retain(|line| !line.is_expired());
    }

    pub fn push_chat(&mut self, text: impl Into<String>) {
        self.push_chat_colored(text, Color::WHITE);
    }

    pub fn push_chat_colored(&mut self, text: impl Into<String>, color: Color) {
        self.chat.push(ChatLine::new(text, color));
    }

    pub fn add_score(&mut self, team: Team, name: impl Into<String>, kills: u32) {
        self.scores.push(ScoreEntry::new(team, name, kills));
    }

    pub fn clear_scores(&mut self) {
        self.scores.clear();
    }

    pub fn set_scoreboard_visible(&mut self, visible: bool) {
        self.scoreboard_visible = visible;
    }

    pub fn toggle_scoreboard(&mut self) {
        self.scoreboard_visible = !self.scoreboard_visible;
    }

    /// Paints the whole HUD into `bitmap`, using its size as the screen size.
    pub fn draw(&self, bitmap: &mut Bitmap) {
        let width = bitmap.width() as i32;
        let height = bitmap.height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }

        self.draw_crosshair(bitmap, width, height);
        self.draw_status(bitmap, width);
        self.draw_health(bitmap, width, height);
        self.draw_ammo(bitmap, width, height);
        self.draw_blocks_and_grenades(bitmap, width, height);
        self.draw_chat(bitmap, height);
        if self.scoreboard_visible {
            self.draw_scoreboard(bitmap, width, height);
        }
    }

    fn draw_crosshair(&self, bitmap: &mut Bitmap, width: i32, height: i32) {
        if !self.alive {
            return;
        }
        let cx = width / 2;
        let cy = height / 2;
        let color = Color::rgba(255, 255, 255, 220);
        let gap = 3;
        let reach = 9;
        for offset in gap..=reach {
            draw::blend_pixel(bitmap, cx + offset, cy, color);
            draw::blend_pixel(bitmap, cx - offset, cy, color);
            draw::blend_pixel(bitmap, cx, cy + offset, color);
            draw::blend_pixel(bitmap, cx, cy - offset, color);
        }
        draw::blend_pixel(bitmap, cx, cy, color);
    }

    fn draw_status(&self, bitmap: &mut Bitmap, width: i32) {
        let (text, color) = if self.alive {
            ("ALIVE", self.healthy)
        } else {
            ("DEAD", self.critical)
        };
        let (text_width, _) = self.font.measure_text(text);
        let x = (width - text_width as i32) / 2;
        self.font.draw_text(bitmap, x, MARGIN, text, color);
    }

    fn draw_health(&self, bitmap: &mut Bitmap, _width: i32, height: i32) {
        let text_height = self.font.glyph_height() as i32;
        let y = height - MARGIN - text_height - 4 - HEALTH_BAR_HEIGHT;
        let label = format!("HEALTH {}", self.health.max(0));
        self.font.draw_text(bitmap, MARGIN, y, &label, self.text);

        let ratio = if self.max_health > 0 {
            (self.health as f32 / self.max_health as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let color = if ratio > 0.5 {
            self.healthy
        } else if ratio > 0.25 {
            self.warning
        } else {
            self.critical
        };
        let bar = Rect::new(
            MARGIN,
            y + text_height + 4,
            HEALTH_BAR_WIDTH,
            HEALTH_BAR_HEIGHT,
        );
        draw::fill_rect(bitmap, bar, Color::rgba(0, 0, 0, 180));
        let filled = (bar.width as f32 * ratio).round() as i32;
        draw::fill_rect(bitmap, Rect::new(bar.x, bar.y, filled, bar.height), color);
    }

    fn draw_ammo(&self, bitmap: &mut Bitmap, width: i32, height: i32) {
        let label = format!("AMMO {}/{}", self.clip, self.stock);
        let (text_width, text_height) = self.font.measure_text(&label);
        let x = width - MARGIN - text_width as i32;
        let y = height - MARGIN - text_height as i32;
        self.font.draw_text(bitmap, x, y, &label, self.text);
    }

    fn draw_blocks_and_grenades(&self, bitmap: &mut Bitmap, width: i32, height: i32) {
        let label = format!("BLOCKS {}   GRENADES {}", self.blocks, self.grenades);
        let (text_width, text_height) = self.font.measure_text(&label);
        let x = (width - text_width as i32) / 2;
        let y = height - MARGIN - text_height as i32;
        self.font.draw_text(bitmap, x, y, &label, self.text);
    }

    fn draw_chat(&self, bitmap: &mut Bitmap, height: i32) {
        let text_height = self.font.glyph_height() as i32;
        let health_top = height - MARGIN - text_height - 4 - HEALTH_BAR_HEIGHT;
        let mut y = health_top.saturating_sub(6);

        for line in self.chat.iter().rev().take(MAX_CHAT_LINES) {
            let alpha = line.alpha();
            if alpha <= 0.0 {
                continue;
            }
            let color = line.color.fade(alpha);
            let (_, line_height) = self.font.measure_text(&line.text);
            y = y.saturating_sub(line_height as i32);
            if y < MARGIN {
                break;
            }
            self.font.draw_text(bitmap, MARGIN, y, &line.text, color);
            y = y.saturating_sub(2);
        }
    }

    fn draw_scoreboard(&self, bitmap: &mut Bitmap, width: i32, height: i32) {
        let row_height = self.font.line_height() as i32;
        let padding = 8;
        let team_column = self.font.measure_text("GREEN").0 as i32 + 14;
        let kills_column = self.font.measure_text("KILLS").0 as i32 + 8;
        let name_column = self
            .scores
            .iter()
            .map(|entry| self.font.measure_text(&entry.name).0 as i32)
            .max()
            .unwrap_or(48)
            .max(self.font.measure_text("NAME").0 as i32)
            + 14;

        let table_width = (padding * 2 + team_column + name_column + kills_column).max(230);
        let rows = self.scores.len().min(MAX_SCORE_ROWS);
        let table_height = padding * 2 + row_height * (2 + rows as i32);
        let rect = Rect::new(
            (width - table_width) / 2,
            (height - table_height) / 2,
            table_width,
            table_height,
        );
        draw::fill_rect(bitmap, rect, self.panel);
        draw::stroke_rect(bitmap, rect, self.accent, 1);

        let inner = rect.inset(padding);
        let title = "SCOREBOARD";
        let (title_width, _) = self.font.measure_text(title);
        self.font.draw_text(
            bitmap,
            inner.x + (inner.width - title_width as i32) / 2,
            inner.y,
            title,
            self.accent,
        );

        let header_y = inner.y + row_height;
        self.font
            .draw_text(bitmap, inner.x, header_y, "TEAM", self.text);
        self.font
            .draw_text(bitmap, inner.x + team_column, header_y, "NAME", self.text);
        self.font.draw_text(
            bitmap,
            inner.right() - kills_column,
            header_y,
            "KILLS",
            self.text,
        );

        let mut sorted: Vec<&ScoreEntry> = self.scores.iter().collect();
        sorted.sort_by(|left, right| {
            right
                .kills
                .cmp(&left.kills)
                .then_with(|| left.name.cmp(&right.name))
        });

        let mut y = inner.y + row_height * 2;
        for entry in sorted.into_iter().take(MAX_SCORE_ROWS) {
            self.font
                .draw_text(bitmap, inner.x, y, entry.team.label(), entry.team.color());
            self.font
                .draw_text(bitmap, inner.x + team_column, y, &entry.name, self.text);
            let kills = entry.kills.to_string();
            let (kills_width, _) = self.font.measure_text(&kills);
            self.font.draw_text(
                bitmap,
                inner.right() - kills_width as i32,
                y,
                &kills,
                self.accent,
            );
            y += row_height;
        }
    }
}
