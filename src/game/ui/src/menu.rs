//! The main menu model.
//!
//! The menu is intentionally data-first: keyboard and mouse handlers update the
//! selection, `activate` returns a [`MenuAction`], and `draw` paints the menu
//! with the code-defined font. The application decides what an action means.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

/// What the main menu can ask the application to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuAction {
    Play,
    Connect,
    JoinServer,
    /// Cycle the team used for the next match.
    CycleTeam,
    /// Cycle the weapon used for the next match.
    CycleWeapon,
    Preferences,
    Quit,
}

impl MenuAction {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Connect => "Connect",
            Self::JoinServer => "Join server",
            Self::CycleTeam => "Team",
            Self::CycleWeapon => "Weapon",
            Self::Preferences => "Preferences",
            Self::Quit => "Quit",
        }
    }
}

/// One menu row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    pub action: MenuAction,
}

impl MenuItem {
    pub fn new(action: MenuAction) -> Self {
        Self {
            label: action.label().to_owned(),
            action,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

/// Keyboard events understood by the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Enter,
    Escape,
}

/// The main menu model with retained selection and item rectangles.
#[derive(Debug, Clone)]
pub struct Menu {
    pub title: String,
    items: Vec<MenuItem>,
    selected: usize,
    rect: Rect,
    font: BitmapFont,
    item_padding: i32,
    item_spacing: i32,
    pub panel_color: Color,
    pub border_color: Color,
    pub normal_color: Color,
    pub selected_color: Color,
    pub text_color: Color,
    pub selected_text_color: Color,
    pub muted_color: Color,
}

impl Default for Menu {
    fn default() -> Self {
        Self::main()
    }
}

impl Menu {
    /// The startup menu shown before a match: offline Play, Connect to a
    /// server, the team/weapon used for the next match, Preferences, Quit.
    pub fn startup() -> Self {
        Self::new(vec![
            MenuItem::new(MenuAction::Play),
            MenuItem::new(MenuAction::Connect),
            MenuItem::new(MenuAction::CycleTeam),
            MenuItem::new(MenuAction::CycleWeapon),
            MenuItem::new(MenuAction::Preferences),
            MenuItem::new(MenuAction::Quit),
        ])
        .with_title("OpenSpades RS")
    }

    /// The default main menu: Join server, Preferences, Quit.
    pub fn main() -> Self {
        Self::new(vec![
            MenuItem::new(MenuAction::JoinServer),
            MenuItem::new(MenuAction::Preferences),
            MenuItem::new(MenuAction::Quit),
        ])
    }

    /// Builds a menu from arbitrary items. An empty menu has no selection and
    /// `activate` returns `None`.
    pub fn new(items: Vec<MenuItem>) -> Self {
        Self {
            title: "OPENSPADES".to_owned(),
            items,
            selected: 0,
            rect: Rect::ZERO,
            font: BitmapFont::new(),
            item_padding: 8,
            item_spacing: 6,
            panel_color: Color::rgba(10, 16, 22, 210),
            border_color: Color::rgba(140, 155, 170, 200),
            normal_color: Color::rgba(28, 36, 46, 200),
            selected_color: Color::rgba(70, 95, 118, 240),
            text_color: Color::WHITE,
            selected_text_color: Color::YELLOW,
            muted_color: Color::rgba(160, 168, 176, 220),
        }
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    /// Replaces the font used for item labels (the title keeps its larger
    /// scale). Useful after the application recomputes the UI scale.
    pub fn set_font(&mut self, font: BitmapFont) {
        self.font = font;
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    /// Replaces the label of the first item with `action`. Returns `false`
    /// when the menu has no such item.
    pub fn set_label(&mut self, action: MenuAction, label: impl Into<String>) -> bool {
        if let Some(item) = self.items.iter_mut().find(|item| item.action == action) {
            item.label = label.into();
            true
        } else {
            false
        }
    }

    /// Current label of the first item with `action`, if present.
    pub fn label_for(&self, action: MenuAction) -> Option<&str> {
        self.items
            .iter()
            .find(|item| item.action == action)
            .map(|item| item.label.as_str())
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selected_action(&self) -> Option<MenuAction> {
        self.items.get(self.selected).map(|item| item.action)
    }

    /// Moves the selection down, wrapping at the end.
    pub fn select_next(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.items.len();
    }

    /// Moves the selection up, wrapping at the start.
    pub fn select_previous(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = if self.selected == 0 {
            self.items.len() - 1
        } else {
            self.selected - 1
        };
    }

    /// Selects an item by index. Returns `false` for an out-of-range index.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.items.len() {
            self.selected = index;
            true
        } else {
            false
        }
    }

    /// Activates the current selection and returns its action.
    ///
    /// A menu always selects an item; an empty custom menu has nothing to
    /// activate, so it falls back to [`MenuAction::Quit`]. Use
    /// [`Menu::selected_action`] when an `Option` is wanted.
    pub fn activate(&mut self) -> MenuAction {
        self.selected_action().unwrap_or(MenuAction::Quit)
    }

    /// Handles a keyboard event. Up/Down change the selection; Enter activates
    /// the current item and returns its action.
    pub fn on_key(&mut self, key: MenuKey) -> Option<MenuAction> {
        match key {
            MenuKey::Up => {
                self.select_previous();
                None
            }
            MenuKey::Down => {
                self.select_next();
                None
            }
            MenuKey::Enter => Some(self.activate()),
            MenuKey::Escape => None,
        }
    }

    /// Changes the selection if the pointer is over an item.
    ///
    /// Returns whether the selection changed.
    pub fn on_mouse_move(&mut self, x: i32, y: i32) -> bool {
        if let Some(index) = self.item_at(x, y)
            && self.selected != index
        {
            self.selected = index;
            return true;
        }
        false
    }

    /// Clicks at `(x, y)`. If an item is hit, it becomes selected and its action
    /// is returned.
    pub fn on_click(&mut self, x: i32, y: i32) -> Option<MenuAction> {
        let index = self.item_at(x, y)?;
        self.selected = index;
        self.selected_action()
    }

    pub fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Returns the rectangle of an item after [`Menu::layout`].
    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        if index >= self.items.len() {
            return None;
        }
        let item_height = self.item_height();
        let total_height = self.items.len() as i32 * item_height
            + self.items.len().saturating_sub(1) as i32 * self.item_spacing;
        let start_y = self.rect.y + (self.rect.height - total_height) / 2;
        let item_width = (self.rect.width * 3 / 4).max(140).min(self.rect.width);
        let x = self.rect.x + (self.rect.width - item_width) / 2;
        let y = start_y + index as i32 * (item_height + self.item_spacing);
        Some(Rect::new(x, y, item_width, item_height))
    }

    fn item_height(&self) -> i32 {
        self.font.glyph_height() as i32 + self.item_padding * 2
    }

    fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.items.len()).find(|&index| {
            self.item_rect(index)
                .is_some_and(|rect| rect.contains(x, y))
        })
    }

    /// Paints the title, items and footer into `bitmap`.
    pub fn draw(&self, bitmap: &mut Bitmap) {
        if self.rect.is_empty() {
            return;
        }

        let title_font = BitmapFont::with_scale(2);
        let (title_width, _) = title_font.measure_text(&self.title);
        title_font.draw_text(
            bitmap,
            self.rect.x + (self.rect.width - title_width as i32) / 2,
            self.rect.y + 12,
            &self.title,
            self.selected_text_color,
        );

        for index in 0..self.items.len() {
            let Some(rect) = self.item_rect(index) else {
                continue;
            };
            let selected = index == self.selected;
            let background = if selected {
                self.selected_color
            } else {
                self.normal_color
            };
            draw::fill_rect(bitmap, rect, background);
            draw::stroke_rect(
                bitmap,
                rect,
                if selected {
                    self.selected_text_color
                } else {
                    self.border_color
                },
                1,
            );

            let item = &self.items[index];
            let (text_width, text_height) = self.font.measure_text(&item.label);
            let text_color = if selected {
                self.selected_text_color
            } else {
                self.text_color
            };
            self.font.draw_text(
                bitmap,
                rect.x + (rect.width - text_width as i32) / 2,
                rect.y + (rect.height - text_height as i32) / 2,
                &item.label,
                text_color,
            );
        }

        let footer = "UP/DOWN SELECT   ENTER ACTIVATE";
        let (footer_width, footer_height) = self.font.measure_text(footer);
        self.font.draw_text(
            bitmap,
            self.rect.x + (self.rect.width - footer_width as i32) / 2,
            self.rect.bottom() - footer_height as i32 - 10,
            footer,
            self.muted_color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_menu_lists_play_connect_team_weapon_preferences_quit() {
        let menu = Menu::startup();
        assert_eq!(menu.title, "OpenSpades RS");
        let labels: Vec<&str> = menu
            .items()
            .iter()
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["Play", "Connect", "Team", "Weapon", "Preferences", "Quit"]
        );
        assert_eq!(menu.selected_action(), Some(MenuAction::Play));
    }

    #[test]
    fn startup_menu_labels_can_be_updated() {
        let mut menu = Menu::startup();
        assert!(menu.set_label(MenuAction::CycleTeam, "Team: Red"));
        assert!(menu.set_label(MenuAction::CycleWeapon, "Weapon: SMG"));
        assert_eq!(menu.label_for(MenuAction::CycleTeam), Some("Team: Red"));
        assert_eq!(menu.label_for(MenuAction::CycleWeapon), Some("Weapon: SMG"));
        assert_eq!(
            menu.items()[2].label.as_str(),
            "Team: Red",
            "the label lives on the existing row"
        );
        assert!(
            !menu.set_label(MenuAction::JoinServer, "Nope"),
            "missing actions are reported"
        );
    }

    #[test]
    fn startup_menu_draws_title_and_items() {
        let mut menu = Menu::startup();
        menu.layout(Rect::new(0, 0, 320, 220));

        let mut bitmap = Bitmap::new(320, 220).unwrap();
        menu.draw(&mut bitmap);

        let drawn = bitmap.pixels().iter().filter(|pixel| **pixel != 0).count();
        assert!(drawn > 0);
        let first = menu.item_rect(0).unwrap();
        assert!(first.width > 0 && first.height > 0);
    }
}
