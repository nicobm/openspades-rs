//! The drawn scoreboard model.
//!
//! Two teams are shown side by side inside a centred panel. Each column has a
//! header with the team name and score, then its players sorted by kills with
//! alive/dead state. The local player's row is highlighted.
//!
//! The model is intentionally decoupled from the client world: the app feeds it
//! plain names, kills, teams and scores. Drawing uses only the code-defined
//! bitmap font.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

/// Number of teams the scoreboard can show.
pub const MAX_SCOREBOARD_TEAMS: usize = 2;

/// One player line on the scoreboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreRow {
    /// Team index (`0` or `1`).
    pub team: usize,
    pub name: String,
    pub kills: u32,
    pub alive: bool,
    /// Whether this is the local player, drawn with a highlight.
    pub local: bool,
}

impl ScoreRow {
    pub fn new(team: usize, name: impl Into<String>, kills: u32) -> Self {
        Self {
            team,
            name: name.into(),
            kills,
            alive: true,
            local: false,
        }
    }

    pub fn with_alive(mut self, alive: bool) -> Self {
        self.alive = alive;
        self
    }

    pub fn with_local(mut self, local: bool) -> Self {
        self.local = local;
        self
    }
}

/// One team header: display name, score and accent colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreboardTeam {
    pub name: String,
    pub score: u32,
    pub color: Color,
}

impl ScoreboardTeam {
    pub fn new(name: impl Into<String>, score: u32, color: Color) -> Self {
        Self {
            name: name.into(),
            score,
            color,
        }
    }
}

/// The complete scoreboard state and its painter.
#[derive(Debug, Clone)]
pub struct Scoreboard {
    pub font: BitmapFont,
    rows: Vec<ScoreRow>,
    teams: [ScoreboardTeam; MAX_SCOREBOARD_TEAMS],
    pub panel: Color,
    pub border: Color,
    pub text: Color,
    pub heading: Color,
    pub dead: Color,
    pub alive: Color,
    pub local_highlight: Color,
}

impl Default for Scoreboard {
    fn default() -> Self {
        Self {
            font: BitmapFont::new(),
            rows: Vec::new(),
            teams: [
                ScoreboardTeam::new("BLUE", 0, Color::rgb(90, 150, 245)),
                ScoreboardTeam::new("GREEN", 0, Color::rgb(95, 210, 120)),
            ],
            panel: Color::rgba(8, 12, 18, 230),
            border: Color::rgba(240, 220, 120, 220),
            text: Color::WHITE,
            heading: Color::rgb(160, 170, 185),
            dead: Color::rgb(150, 150, 150),
            alive: Color::rgb(120, 225, 130),
            local_highlight: Color::rgba(240, 220, 120, 60),
        }
    }
}

impl Scoreboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    /// Removes every player row, keeping the team headers.
    pub fn clear_players(&mut self) {
        self.rows.clear();
    }

    /// Removes every player row and resets the team scores.
    pub fn clear(&mut self) {
        self.rows.clear();
        for team in &mut self.teams {
            team.score = 0;
        }
    }

    /// Sets a team header. Out-of-range indexes are ignored.
    pub fn set_team(&mut self, index: usize, name: impl Into<String>, score: u32, color: Color) {
        if let Some(team) = self.teams.get_mut(index) {
            team.name = name.into();
            team.score = score;
            team.color = color;
        }
    }

    /// Returns a team header by index.
    pub fn team(&self, index: usize) -> Option<&ScoreboardTeam> {
        self.teams.get(index)
    }

    /// Adds a player row. Teams outside `0..2` are rejected (spectators are not
    /// part of the two-team table).
    pub fn push_player(
        &mut self,
        team: usize,
        name: impl Into<String>,
        kills: u32,
        alive: bool,
        local: bool,
    ) -> bool {
        if team >= MAX_SCOREBOARD_TEAMS {
            return false;
        }
        self.rows.push(
            ScoreRow::new(team, name, kills)
                .with_alive(alive)
                .with_local(local),
        );
        true
    }

    /// Appends a prepared row. Rows for teams outside `0..2` are rejected.
    pub fn push_row(&mut self, row: ScoreRow) -> bool {
        if row.team >= MAX_SCOREBOARD_TEAMS {
            return false;
        }
        self.rows.push(row);
        true
    }

    pub fn rows(&self) -> &[ScoreRow] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Rows for one team sorted by kills (descending) and then name.
    pub fn sorted_rows(&self, team: usize) -> Vec<&ScoreRow> {
        let mut rows: Vec<&ScoreRow> = self.rows.iter().filter(|row| row.team == team).collect();
        rows.sort_by(|left, right| {
            right
                .kills
                .cmp(&left.kills)
                .then_with(|| left.name.cmp(&right.name))
        });
        rows
    }

    /// Rows for every team sorted by kills (descending), then by team and name.
    /// Useful for tests and external consumers.
    pub fn sorted_all(&self) -> Vec<&ScoreRow> {
        let mut rows: Vec<&ScoreRow> = self.rows.iter().collect();
        rows.sort_by(|left, right| {
            right
                .kills
                .cmp(&left.kills)
                .then_with(|| left.team.cmp(&right.team))
                .then_with(|| left.name.cmp(&right.name))
        });
        rows
    }

    /// Whether any row is marked as the local player.
    pub fn has_local_player(&self) -> bool {
        self.rows.iter().any(|row| row.local)
    }

    /// Paints the table centred in `bitmap`.
    pub fn draw(&self, bitmap: &mut Bitmap) {
        let width = bitmap.width() as i32;
        let height = bitmap.height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }

        let row_height = self.font.line_height() as i32;
        if row_height <= 0 {
            return;
        }
        let padding = 8;
        let column_gap = 16;
        let heading_height = row_height;
        let header_height = row_height + 5;

        let max_rows = (0..MAX_SCOREBOARD_TEAMS)
            .map(|team| self.sorted_rows(team).len())
            .max()
            .unwrap_or(0);

        // Widths from the longest name and the kill/status columns.
        let name_width = self
            .rows
            .iter()
            .map(|row| self.font.measure_text(&row.name).0 as i32)
            .max()
            .unwrap_or(0)
            .max(self.font.measure_text("NAME").0 as i32)
            + 8;
        let kills_width = self
            .rows
            .iter()
            .map(|row| self.font.measure_text(&row.kills.to_string()).0 as i32)
            .max()
            .unwrap_or(0)
            .max(self.font.measure_text("KILLS").0 as i32)
            + 8;
        let status_width = self.font.measure_text("DEAD").0 as i32 + 2;

        let header_width = (0..MAX_SCOREBOARD_TEAMS)
            .filter_map(|team| self.team(team))
            .map(|team| {
                self.font.measure_text(&team.name).0 as i32
                    + self.font.measure_text(&team.score.to_string()).0 as i32
                    + 24
            })
            .max()
            .unwrap_or(0);

        let desired_column = (name_width + kills_width + status_width)
            .max(header_width)
            .max(120);
        let max_column = ((width - padding * 2 - column_gap - 8) / 2).max(70);
        let column_width = desired_column.min(max_column);

        let table_width = padding * 2 + column_width * 2 + column_gap;
        let table_height =
            padding * 2 + header_height + heading_height + row_height * max_rows as i32;
        let table = Rect::new(
            (width - table_width) / 2,
            (height - table_height) / 2,
            table_width,
            table_height,
        );
        draw::fill_rect(bitmap, table, self.panel);
        draw::stroke_rect(bitmap, table, self.border, 1);

        for team_index in 0..MAX_SCOREBOARD_TEAMS {
            let column_x = table.x + padding + team_index as i32 * (column_width + column_gap);
            self.draw_team_column(
                bitmap,
                team_index,
                column_x,
                table.y + padding,
                column_width,
                row_height,
                header_height,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_team_column(
        &self,
        bitmap: &mut Bitmap,
        team_index: usize,
        x: i32,
        y: i32,
        width: i32,
        row_height: i32,
        header_height: i32,
    ) {
        let team = &self.teams[team_index];

        self.font.draw_text(bitmap, x, y, &team.name, team.color);
        let score = team.score.to_string();
        let (score_width, _) = self.font.measure_text(&score);
        self.font
            .draw_text(bitmap, x + width - score_width as i32, y, &score, self.text);

        let underline_y = y + row_height + 1;
        draw::fill_rect(
            bitmap,
            Rect::new(x, underline_y, width, 1),
            team.color.with_alpha(170),
        );

        let heading_y = y + header_height;
        let status_width = self.font.measure_text("DEAD").0 as i32 + 2;
        let kills_width = self.font.measure_text("KILLS").0 as i32 + 8;
        self.font
            .draw_text(bitmap, x, heading_y, "NAME", self.heading);
        self.font.draw_text(
            bitmap,
            x + width - status_width - kills_width,
            heading_y,
            "KILLS",
            self.heading,
        );
        self.font.draw_text(
            bitmap,
            x + width - status_width,
            heading_y,
            "ALIVE",
            self.heading,
        );

        let mut row_y = heading_y + row_height;
        for row in self.sorted_rows(team_index) {
            if row.local {
                draw::fill_rect(
                    bitmap,
                    Rect::new(x - 2, row_y - 1, width + 4, row_height),
                    self.local_highlight,
                );
            }
            let name_color = if row.local {
                self.border
            } else if row.alive {
                self.text
            } else {
                self.dead
            };
            self.font.draw_text(bitmap, x, row_y, &row.name, name_color);

            let kills = row.kills.to_string();
            let (kills_text_width, _) = self.font.measure_text(&kills);
            self.font.draw_text(
                bitmap,
                x + width - status_width - kills_width + kills_width - kills_text_width as i32 - 8,
                row_y,
                &kills,
                if row.alive { self.text } else { self.dead },
            );

            let (status, status_color) = if row.alive {
                ("ALIVE", self.alive)
            } else {
                ("DEAD", self.dead)
            };
            self.font.draw_text(
                bitmap,
                x + width - status_width,
                row_y,
                status,
                status_color,
            );
            row_y += row_height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_nonzero(bitmap: &Bitmap) -> usize {
        bitmap.pixels().iter().filter(|pixel| **pixel != 0).count()
    }

    fn team_scoreboard() -> Scoreboard {
        let mut board = Scoreboard::new();
        board.set_team(0, "Blue", 12, Color::BLUE);
        board.set_team(1, "Green", 7, Color::GREEN);
        board.push_player(0, "Alice", 9, true, false);
        board.push_player(0, "Bob", 15, false, false);
        board.push_player(0, "Carol", 15, true, true);
        board.push_player(1, "Dave", 4, true, false);
        board
    }

    #[test]
    fn rows_sort_by_kills_then_name_within_each_team() {
        let board = team_scoreboard();
        let blue: Vec<&str> = board
            .sorted_rows(0)
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(blue, vec!["Bob", "Carol", "Alice"]);
        let green: Vec<&str> = board
            .sorted_rows(1)
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(green, vec!["Dave"]);
        assert_eq!(board.sorted_rows(2).len(), 0);

        let all: Vec<&str> = board
            .sorted_all()
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(all, vec!["Bob", "Carol", "Alice", "Dave"]);
    }

    #[test]
    fn model_tracks_local_player_and_teams() {
        let mut board = team_scoreboard();
        assert!(board.has_local_player());
        assert_eq!(board.team(0).unwrap().score, 12);
        assert_eq!(board.team(1).unwrap().name, "Green");
        assert_eq!(board.len(), 4);
        assert!(
            board
                .rows()
                .iter()
                .any(|row| row.local && row.name == "Carol")
        );
        assert!(!board.push_player(2, "Spec", 0, true, false));
        assert!(!board.push_row(ScoreRow::new(5, "Weird", 0)));
        assert!(board.push_row(ScoreRow::new(1, "Eve", 2).with_alive(false)));
        assert_eq!(board.len(), 5);
        board.clear_players();
        assert!(board.is_empty());
        board.clear();
        assert_eq!(board.team(0).unwrap().score, 0);
    }

    #[test]
    fn drawing_produces_a_centred_table() {
        let mut bitmap = Bitmap::new(360, 220).unwrap();
        let board = team_scoreboard();
        board.draw(&mut bitmap);
        assert!(count_nonzero(&bitmap) > 0);
        // Empty margin, painted centre.
        let centre = Rect::new(40, 60, 280, 100);
        let mut centre_pixels = 0;
        for y in centre.y..centre.bottom() {
            for x in centre.x..centre.right() {
                if bitmap.get_pixel(x, y).unwrap() != 0 {
                    centre_pixels += 1;
                }
            }
        }
        assert!(centre_pixels > 0);
        assert_eq!(bitmap.get_pixel(1, 1).unwrap(), 0);
        assert_eq!(bitmap.get_pixel(358, 218).unwrap(), 0);
    }

    #[test]
    fn local_row_highlight_changes_pixels() {
        let highlighted = team_scoreboard();
        let mut plain = team_scoreboard();
        for row in &mut plain.rows {
            row.local = false;
        }

        let mut with_local_bitmap = Bitmap::new(360, 220).unwrap();
        let mut without_local_bitmap = Bitmap::new(360, 220).unwrap();
        highlighted.draw(&mut with_local_bitmap);
        plain.draw(&mut without_local_bitmap);

        let mut differences = 0;
        for y in 0..220 {
            for x in 0..360 {
                if with_local_bitmap.get_pixel(x, y).unwrap()
                    != without_local_bitmap.get_pixel(x, y).unwrap()
                {
                    differences += 1;
                }
            }
        }
        assert!(differences > 0);
    }

    #[test]
    fn empty_scoreboard_still_draws_headers() {
        let mut bitmap = Bitmap::new(320, 200).unwrap();
        let board = Scoreboard::new();
        board.draw(&mut bitmap);
        assert!(count_nonzero(&bitmap) > 0);
    }
}
