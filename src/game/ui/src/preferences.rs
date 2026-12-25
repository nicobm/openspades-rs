//! Preferences model with tabs and typed values.
//!
//! A [`Preferences`] value owns its categories and items. The application reads
//! the typed [`PreferenceKind`] to persist or apply a setting; this module only
//! changes and draws the model. Nothing here writes a config file.

use osp_core::bitmap::Bitmap;

use crate::console::fit_text;
use crate::draw;
use crate::font::BitmapFont;
use crate::view::{Color, Rect};

const TAB_WIDTH: i32 = 130;
const TAB_GAP: i32 = 12;
const ROW_PADDING: i32 = 8;
const INNER_PADDING: i32 = 12;

/// A typed preference value.
///
/// Numeric variants carry their own bounds and step size so increment and
/// decrement are total operations: values are always clamped into range.
#[derive(Debug, Clone, PartialEq)]
pub enum PreferenceKind {
    Bool {
        value: bool,
    },
    Int {
        value: i64,
        min: i64,
        max: i64,
        step: i64,
    },
    Float {
        value: f32,
        min: f32,
        max: f32,
        step: f32,
    },
    String {
        value: String,
    },
    Enum {
        options: Vec<String>,
        selected: usize,
    },
}

impl PreferenceKind {
    pub fn boolean(value: bool) -> Self {
        Self::Bool { value }
    }

    /// Creates a clamped integer preference with a positive step (defaults to
    /// one when `step` is zero).
    pub fn integer(value: i64, min: i64, max: i64, step: i64) -> Self {
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        let step = step.checked_abs().unwrap_or(i64::MAX).max(1);
        Self::Int {
            value: value.clamp(min, max),
            min,
            max,
            step,
        }
    }

    /// Creates a clamped floating-point preference with a positive step
    /// (defaults to one when `step` is zero or not finite).
    pub fn number(value: f32, min: f32, max: f32, step: f32) -> Self {
        let min = if min.is_finite() { min } else { 0.0 };
        let max = if max.is_finite() { max } else { min };
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        let value = if value.is_finite() {
            value.clamp(min, max)
        } else {
            min
        };
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            1.0
        };
        Self::Float {
            value,
            min,
            max,
            step,
        }
    }

    pub fn text(value: impl Into<String>) -> Self {
        Self::String {
            value: value.into(),
        }
    }

    /// Creates a choice. An out-of-range `selected` index is clamped; options
    /// may be empty, in which case the value renders as an empty string.
    pub fn choice<S, I>(options: I, selected: usize) -> Self
    where
        S: Into<String>,
        I: IntoIterator<Item = S>,
    {
        let options: Vec<String> = options.into_iter().map(Into::into).collect();
        let selected = if options.is_empty() {
            0
        } else {
            selected.min(options.len() - 1)
        };
        Self::Enum { options, selected }
    }

    /// Human-readable value, used by the panel and by callers that persist the
    /// model as text.
    pub fn display_value(&self) -> String {
        match self {
            Self::Bool { value } => {
                if *value {
                    "ON".to_owned()
                } else {
                    "OFF".to_owned()
                }
            }
            Self::Int { value, .. } => value.to_string(),
            Self::Float { value, .. } => format_float(*value),
            Self::String { value } => value.clone(),
            Self::Enum { options, selected } => options.get(*selected).cloned().unwrap_or_default(),
        }
    }

    pub fn value_bool(&self) -> Option<bool> {
        match self {
            Self::Bool { value } => Some(*value),
            _ => None,
        }
    }

    pub fn value_int(&self) -> Option<i64> {
        match self {
            Self::Int { value, .. } => Some(*value),
            _ => None,
        }
    }

    pub fn value_float(&self) -> Option<f32> {
        match self {
            Self::Float { value, .. } => Some(*value),
            _ => None,
        }
    }

    pub fn value_string(&self) -> Option<&str> {
        match self {
            Self::String { value } => Some(value),
            _ => None,
        }
    }

    pub fn value_enum(&self) -> Option<(&[String], usize)> {
        match self {
            Self::Enum { options, selected } => Some((options, *selected)),
            _ => None,
        }
    }

    /// Returns whether the value can be changed with increment/decrement.
    pub fn is_adjustable(&self) -> bool {
        !matches!(self, Self::String { .. })
    }

    /// Changes the value by one step.
    ///
    /// Booleans toggle for either direction. Integers and floats move by
    /// `step * direction` and clamp into their range. Enums wrap in either
    /// direction. Strings are unchanged. Returns whether the value changed.
    pub fn adjust(&mut self, direction: i32) -> bool {
        if direction == 0 {
            return false;
        }
        match self {
            Self::Bool { value } => {
                *value = !*value;
                true
            }
            Self::Int {
                value,
                min,
                max,
                step,
            } => {
                let delta = step.saturating_mul(direction.signum() as i64);
                let next = value.saturating_add(delta);
                let next = if next < *min {
                    *min
                } else if next > *max {
                    *max
                } else {
                    next
                };
                let changed = next != *value;
                *value = next;
                changed
            }
            Self::Float {
                value,
                min,
                max,
                step,
            } => {
                let delta = *step * direction.signum() as f32;
                let next = *value + delta;
                let next = if next < *min {
                    *min
                } else if next > *max {
                    *max
                } else {
                    next
                };
                let changed = (next - *value).abs() > f32::EPSILON;
                *value = next;
                changed
            }
            Self::String { .. } => false,
            Self::Enum { options, selected } => {
                let length = options.len();
                if length <= 1 {
                    return false;
                }
                let next = if direction > 0 {
                    (*selected + 1) % length
                } else {
                    (*selected + length - 1) % length
                };
                let changed = next != *selected;
                *selected = next;
                changed
            }
        }
    }

    /// Replaces the contents of a [`PreferenceKind::String`] value.
    /// Returns `false` for every other variant.
    /// Formats the value for a `key: value` config line.
    pub fn config_value(&self) -> String {
        match self {
            Self::Bool { value } => if *value { "1" } else { "0" }.to_owned(),
            Self::Int { value, .. } => value.to_string(),
            Self::Float { value, .. } => format!("{value}"),
            Self::String { value } => value.clone(),
            Self::Enum { options, selected } => options
                .get(*selected)
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// Parses and applies a `key: value` config string, clamping numbers into
    /// range. Returns `false` when the value cannot be parsed for this type.
    pub fn set_from_config_str(&mut self, raw: &str) -> bool {
        let raw = raw.trim();
        match self {
            Self::Bool { value } => match raw.to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => {
                    *value = true;
                    true
                }
                "0" | "false" | "no" | "off" => {
                    *value = false;
                    true
                }
                _ => false,
            },
            Self::Int {
                value, min, max, ..
            } => {
                let Ok(parsed) = raw.parse::<i64>() else {
                    return false;
                };
                *value = parsed.clamp(*min, *max);
                true
            }
            Self::Float {
                value, min, max, ..
            } => {
                let Ok(parsed) = raw.parse::<f32>() else {
                    return false;
                };
                if !parsed.is_finite() {
                    return false;
                }
                *value = parsed.clamp(*min, *max);
                true
            }
            Self::String { value } => {
                *value = raw.to_owned();
                true
            }
            Self::Enum { options, selected } => {
                if let Some(pos) = options.iter().position(|opt| opt.eq_ignore_ascii_case(raw)) {
                    *selected = pos;
                    return true;
                }
                if let Ok(index) = raw.parse::<usize>()
                    && index < options.len()
                {
                    *selected = index;
                    return true;
                }
                false
            }
        }
    }

    pub fn set_string(&mut self, text: impl Into<String>) -> bool {
        match self {
            Self::String { value } => {
                *value = text.into();
                true
            }
            _ => false,
        }
    }
}

/// One labelled preference.
#[derive(Debug, Clone, PartialEq)]
pub struct PreferenceItem {
    /// Stable config-style key, for example `cg_fov`.
    pub key: String,
    pub label: String,
    pub kind: PreferenceKind,
}

impl PreferenceItem {
    pub fn new(key: impl Into<String>, label: impl Into<String>, kind: PreferenceKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind,
        }
    }

    pub fn boolean(key: impl Into<String>, label: impl Into<String>, value: bool) -> Self {
        Self::new(key, label, PreferenceKind::boolean(value))
    }

    pub fn integer(
        key: impl Into<String>,
        label: impl Into<String>,
        value: i64,
        min: i64,
        max: i64,
        step: i64,
    ) -> Self {
        Self::new(key, label, PreferenceKind::integer(value, min, max, step))
    }

    pub fn number(
        key: impl Into<String>,
        label: impl Into<String>,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
    ) -> Self {
        Self::new(key, label, PreferenceKind::number(value, min, max, step))
    }

    pub fn text(
        key: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self::new(key, label, PreferenceKind::text(value))
    }

    pub fn choice<S, I>(
        key: impl Into<String>,
        label: impl Into<String>,
        options: I,
        selected: usize,
    ) -> Self
    where
        S: Into<String>,
        I: IntoIterator<Item = S>,
    {
        Self::new(key, label, PreferenceKind::choice(options, selected))
    }

    pub fn display_value(&self) -> String {
        self.kind.display_value()
    }

    pub fn increment(&mut self) -> bool {
        self.kind.adjust(1)
    }

    pub fn decrement(&mut self) -> bool {
        self.kind.adjust(-1)
    }

    pub fn adjust(&mut self, direction: i32) -> bool {
        self.kind.adjust(direction)
    }
}

/// A named group of preferences, shown as one tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreferenceCategory {
    pub title: String,
    pub items: Vec<PreferenceItem>,
}

impl PreferenceCategory {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            items: Vec::new(),
        }
    }

    pub fn with_item(mut self, item: PreferenceItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn add(&mut self, item: PreferenceItem) {
        self.items.push(item);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The preferences panel: categories, selection and drawing.
#[derive(Debug, Clone)]
pub struct Preferences {
    pub font: BitmapFont,
    categories: Vec<PreferenceCategory>,
    selected_tab: usize,
    item_index: usize,
    rect: Rect,
    pub panel_color: Color,
    pub border_color: Color,
    pub title_color: Color,
    pub tab_color: Color,
    pub selected_tab_color: Color,
    pub tab_text_color: Color,
    pub item_color: Color,
    pub selected_item_color: Color,
    pub text_color: Color,
    pub value_color: Color,
    pub muted_color: Color,
}

impl Default for Preferences {
    fn default() -> Self {
        Self::demo()
    }
}

impl Preferences {
    /// Builds a preferences model from categories.
    pub fn new(categories: Vec<PreferenceCategory>) -> Self {
        Self {
            font: BitmapFont::new(),
            categories,
            selected_tab: 0,
            item_index: 0,
            rect: Rect::ZERO,
            panel_color: Color::rgba(10, 16, 22, 235),
            border_color: Color::rgba(140, 155, 170, 230),
            title_color: Color::YELLOW,
            tab_color: Color::rgba(24, 32, 40, 255),
            selected_tab_color: Color::rgba(70, 95, 118, 255),
            tab_text_color: Color::WHITE,
            item_color: Color::rgba(22, 30, 38, 255),
            selected_item_color: Color::rgba(55, 78, 100, 255),
            text_color: Color::WHITE,
            value_color: Color::rgb(240, 220, 120),
            muted_color: Color::rgb(160, 168, 176),
        }
    }

    /// A small set of representative settings used by the default value.
    pub fn demo() -> Self {
        Self::new(vec![
            PreferenceCategory::new("Game")
                .with_item(PreferenceItem::boolean("cg_showFps", "Show FPS", false))
                .with_item(PreferenceItem::number(
                    "cg_fov",
                    "Field of View",
                    75.0,
                    45.0,
                    120.0,
                    1.0,
                ))
                .with_item(PreferenceItem::integer(
                    "cg_maxFps",
                    "Max FPS",
                    60,
                    30,
                    240,
                    15,
                )),
            PreferenceCategory::new("Controls")
                .with_item(PreferenceItem::number(
                    "cg_mouseSensitivity",
                    "Mouse Sensitivity",
                    1.0,
                    0.1,
                    5.0,
                    0.1,
                ))
                .with_item(PreferenceItem::choice(
                    "cg_keyboardLayout",
                    "Keyboard Layout",
                    ["QWERTY", "AZERTY", "Dvorak"],
                    0,
                )),
            PreferenceCategory::new("Misc")
                .with_item(PreferenceItem::text(
                    "cl_playerName",
                    "Player Name",
                    "Player",
                ))
                .with_item(PreferenceItem::boolean(
                    "cg_chatBeep",
                    "Chat Notifications",
                    true,
                ))
                .with_item(PreferenceItem::choice(
                    "cl_language",
                    "Language",
                    ["English", "Spanish"],
                    0,
                )),
        ])
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    pub fn categories(&self) -> &[PreferenceCategory] {
        &self.categories
    }

    pub fn category_count(&self) -> usize {
        self.categories.len()
    }

    pub fn selected_tab_index(&self) -> usize {
        self.selected_tab
    }

    pub fn current_category(&self) -> Option<&PreferenceCategory> {
        self.categories.get(self.selected_tab)
    }

    /// Items of the selected category (an empty slice if there is none).
    pub fn items(&self) -> &[PreferenceItem] {
        self.current_category()
            .map(|category| category.items.as_slice())
            .unwrap_or(&[])
    }

    pub fn item_count(&self) -> usize {
        self.items().len()
    }

    pub fn selected_item_index(&self) -> usize {
        self.item_index
    }

    pub fn selected_item(&self) -> Option<&PreferenceItem> {
        self.items().get(self.item_index)
    }

    pub fn selected_item_mut(&mut self) -> Option<&mut PreferenceItem> {
        let category_index = self.selected_tab;
        let item_index = self.item_index;
        self.categories
            .get_mut(category_index)?
            .items
            .get_mut(item_index)
    }

    /// Serializes every preference in deterministic `SPConfig.cfg` style
    /// (`key: value`), without touching the filesystem.
    pub fn to_config_string(&self) -> String {
        let mut out = String::new();
        for category in &self.categories {
            out.push_str(&format!("# {}\n", category.title));
            for item in &category.items {
                out.push_str(&format!("{}: {}\n", item.key, item.kind.config_value()));
            }
        }
        out
    }

    /// Loads `key: value` lines (ignoring blanks and `#` comments) into
    /// matching preference items. Returns how many items were updated.
    pub fn load_config_string(&mut self, input: &str) -> usize {
        let mut updated = 0;
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let Some((key, value)) = trimmed.split_once(':') else {
                continue;
            };
            let key = key.trim();
            if let Some(item) = self
                .categories
                .iter_mut()
                .flat_map(|cat| cat.items.iter_mut())
                .find(|item| item.key == key)
                && item.kind.set_from_config_str(value)
            {
                updated += 1;
            }
        }
        updated
    }

    /// Selects a tab by index and resets the item selection to its first row.
    pub fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.categories.len() {
            return false;
        }
        self.selected_tab = index;
        self.item_index = 0;
        true
    }

    /// Selects the next tab, wrapping at the end.
    pub fn next_tab(&mut self) -> bool {
        if self.categories.is_empty() {
            return false;
        }
        self.selected_tab = (self.selected_tab + 1) % self.categories.len();
        self.item_index = 0;
        true
    }

    /// Selects the previous tab, wrapping at the start.
    pub fn previous_tab(&mut self) -> bool {
        if self.categories.is_empty() {
            return false;
        }
        self.selected_tab = if self.selected_tab == 0 {
            self.categories.len() - 1
        } else {
            self.selected_tab - 1
        };
        self.item_index = 0;
        true
    }

    /// Selects an item inside the current category.
    pub fn select_item(&mut self, index: usize) -> bool {
        if index >= self.items().len() {
            return false;
        }
        self.item_index = index;
        true
    }

    /// Selects the next item, wrapping at the end of the category.
    pub fn next_item(&mut self) -> bool {
        let count = self.items().len();
        if count == 0 {
            return false;
        }
        self.item_index = (self.item_index + 1) % count;
        true
    }

    /// Selects the previous item, wrapping at the start of the category.
    pub fn previous_item(&mut self) -> bool {
        let count = self.items().len();
        if count == 0 {
            return false;
        }
        self.item_index = if self.item_index == 0 {
            count - 1
        } else {
            self.item_index - 1
        };
        true
    }

    /// Changes the selected item by `direction`; see [`PreferenceKind::adjust`].
    pub fn adjust_selected(&mut self, direction: i32) -> bool {
        self.selected_item_mut()
            .map(|item| item.adjust(direction))
            .unwrap_or(false)
    }

    pub fn increment(&mut self) -> bool {
        self.adjust_selected(1)
    }

    pub fn decrement(&mut self) -> bool {
        self.adjust_selected(-1)
    }

    /// Activates the selection: toggles a boolean or advances an enum.
    /// Numbers and strings are unchanged and return `false`.
    pub fn activate(&mut self) -> bool {
        let Some(item) = self.selected_item_mut() else {
            return false;
        };
        if matches!(
            &item.kind,
            PreferenceKind::Bool { .. } | PreferenceKind::Enum { .. }
        ) {
            item.adjust(1)
        } else {
            false
        }
    }

    pub fn selected_value_text(&self) -> Option<String> {
        self.selected_item().map(PreferenceItem::display_value)
    }

    /// Replaces the selected string value. Returns `false` for other kinds.
    pub fn set_selected_string(&mut self, value: impl Into<String>) -> bool {
        self.selected_item_mut()
            .map(|item| item.kind.set_string(value))
            .unwrap_or(false)
    }

    // ------------------------------------------------------------------
    // Layout and drawing
    // ------------------------------------------------------------------

    pub fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    fn inner(&self) -> Rect {
        self.rect.inset(INNER_PADDING)
    }

    fn content_top(&self) -> i32 {
        self.inner().y + self.font.line_height() as i32 + 8
    }

    fn row_height(&self) -> i32 {
        self.font.line_height() as i32 + ROW_PADDING
    }

    /// Rectangle of a tab button after [`Preferences::layout`].
    pub fn tab_rect(&self, index: usize) -> Option<Rect> {
        if index >= self.categories.len() {
            return None;
        }
        let inner = self.inner();
        Some(Rect::new(
            inner.x,
            self.content_top() + index as i32 * self.row_height(),
            TAB_WIDTH,
            self.row_height() - 2,
        ))
    }

    /// Rectangle of an item row in the current category.
    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        if index >= self.items().len() {
            return None;
        }
        let inner = self.inner();
        let x = inner.x + TAB_WIDTH + TAB_GAP;
        let width = (inner.right() - x).max(0);
        Some(Rect::new(
            x,
            self.content_top() + index as i32 * self.row_height(),
            width,
            self.row_height() - 2,
        ))
    }

    /// Handles a click on a tab or an item.
    ///
    /// Clicking a tab selects it. Clicking an item selects it, or activates it
    /// if it was already selected. Returns whether anything was handled.
    pub fn on_click(&mut self, x: i32, y: i32) -> bool {
        for index in 0..self.categories.len() {
            if self.tab_rect(index).is_some_and(|rect| rect.contains(x, y)) {
                self.select_tab(index);
                return true;
            }
        }
        for index in 0..self.items().len() {
            if self
                .item_rect(index)
                .is_some_and(|rect| rect.contains(x, y))
            {
                if self.item_index == index {
                    self.activate();
                } else {
                    self.item_index = index;
                }
                return true;
            }
        }
        false
    }

    /// Paints the panel. Does nothing until [`Preferences::layout`] gives it a
    /// non-empty rectangle.
    pub fn draw(&self, bitmap: &mut Bitmap) {
        if self.rect.is_empty() {
            return;
        }
        draw::fill_rect(bitmap, self.rect, self.panel_color);
        draw::stroke_rect(bitmap, self.rect, self.border_color, 1);

        let inner = self.inner();
        if inner.is_empty() {
            return;
        }
        self.font
            .draw_text(bitmap, inner.x, inner.y, "PREFERENCES", self.title_color);

        for index in 0..self.categories.len() {
            let Some(rect) = self.tab_rect(index) else {
                continue;
            };
            let selected = index == self.selected_tab;
            draw::fill_rect(
                bitmap,
                rect,
                if selected {
                    self.selected_tab_color
                } else {
                    self.tab_color
                },
            );
            draw::stroke_rect(
                bitmap,
                rect,
                if selected {
                    self.title_color
                } else {
                    self.border_color.fade(0.6)
                },
                1,
            );
            let title = &self.categories[index].title;
            let (width, height) = self.font.measure_text(title);
            self.font.draw_text(
                bitmap,
                rect.x + (rect.width - width as i32) / 2,
                rect.y + (rect.height - height as i32) / 2,
                title,
                self.tab_text_color,
            );
        }

        let items = self.items();
        for (index, item) in items.iter().enumerate() {
            let Some(rect) = self.item_rect(index) else {
                continue;
            };
            let selected = index == self.item_index;
            draw::fill_rect(
                bitmap,
                rect,
                if selected {
                    self.selected_item_color
                } else {
                    self.item_color
                },
            );
            let label = fit_text(&self.font, &item.label, (rect.width / 2).max(0) as usize);
            self.font
                .draw_text(bitmap, rect.x + 6, rect.y + 4, label, self.text_color);

            let value = item.display_value();
            let value = fit_text(&self.font, &value, (rect.width / 2).max(0) as usize);
            let value_width = self.font.measure_text(value).0 as i32;
            self.font.draw_text(
                bitmap,
                rect.right() - 6 - value_width,
                rect.y + 4,
                value,
                self.value_color,
            );
        }

        let footer = "UP/DOWN SELECT  LEFT/RIGHT CHANGE  ENTER TOGGLE";
        let (footer_width, footer_height) = self.font.measure_text(footer);
        self.font.draw_text(
            bitmap,
            inner.x + (inner.width - footer_width as i32) / 2,
            inner.bottom() - footer_height as i32,
            footer,
            self.muted_color,
        );
    }
}

fn format_float(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let mut text = format!("{value:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_owned();
    }
    text
}
