//! Immediate/retained layout and widget primitives.
//!
//! Widgets keep their last layout rectangle, so [`View::draw`] only has to read
//! it. A [`Container`] is a simple vertical list: it lays its children out from
//! top to bottom and forwards clicks to them.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::font::BitmapFont;

/// An axis-aligned integer rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const ZERO: Self = Self::new(0, 0, 0, 0);

    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_size(width: i32, height: i32) -> Self {
        Self::new(0, 0, width, height)
    }

    pub const fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }

    pub const fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// Shrinks the rectangle by `amount` on every side, clamping at zero size.
    pub const fn inset(&self, amount: i32) -> Self {
        let width = self.width.saturating_sub(amount.saturating_mul(2));
        let height = self.height.saturating_sub(amount.saturating_mul(2));
        Self {
            x: self.x.saturating_add(amount),
            y: self.y.saturating_add(amount),
            width: if width < 0 { 0 } else { width },
            height: if height < 0 { 0 } else { height },
        }
    }

    pub const fn offset(&self, dx: i32, dy: i32) -> Self {
        Self {
            x: self.x.saturating_add(dx),
            y: self.y.saturating_add(dy),
            ..*self
        }
    }

    pub const fn intersection(&self, other: &Self) -> Option<Self> {
        let x = if self.x > other.x { self.x } else { other.x };
        let y = if self.y > other.y { self.y } else { other.y };
        let right = if self.right() < other.right() {
            self.right()
        } else {
            other.right()
        };
        let bottom = if self.bottom() < other.bottom() {
            self.bottom()
        } else {
            other.bottom()
        };
        if right <= x || bottom <= y {
            None
        } else {
            Some(Self::new(x, y, right - x, bottom - y))
        }
    }
}

/// An RGBA colour using the same byte order as [`osp_core::bitmap::Bitmap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const BLACK: Self = Self::new(0, 0, 0, 255);
    pub const WHITE: Self = Self::new(255, 255, 255, 255);
    pub const RED: Self = Self::new(220, 50, 50, 255);
    pub const GREEN: Self = Self::new(80, 210, 100, 255);
    pub const BLUE: Self = Self::new(70, 130, 230, 255);
    pub const YELLOW: Self = Self::new(240, 220, 120, 255);
    pub const GRAY: Self = Self::new(150, 150, 150, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(r, g, b, a)
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self::new(self.r, self.g, self.b, a)
    }

    /// Packed the way `Bitmap` stores pixels: bytes R, G, B, A in little-endian
    /// order, i.e. `r | g << 8 | b << 16 | a << 24`.
    pub const fn to_u32(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16) | ((self.a as u32) << 24)
    }

    pub const fn from_u32(value: u32) -> Self {
        Self::new(
            (value & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            ((value >> 16) & 0xff) as u8,
            ((value >> 24) & 0xff) as u8,
        )
    }

    /// Multiplies the alpha channel by `factor`, clamped to `0.0..=1.0`.
    pub fn fade(self, factor: f32) -> Self {
        let alpha = (self.a as f32 * factor.clamp(0.0, 1.0)).round() as u8;
        self.with_alpha(alpha)
    }
}

/// Horizontal text alignment inside a widget's rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Anything that can be laid out and painted into a bitmap.
pub trait View {
    /// Places the widget in the given rectangle.
    fn layout(&mut self, rect: Rect);

    /// Paints the widget using its last layout rectangle.
    fn draw(&self, target: &mut Bitmap);

    /// Height this widget would like when it is not given an explicit row.
    fn preferred_height(&self) -> i32 {
        0
    }

    /// Handles a click. Returns `true` when a button was activated.
    fn on_click(&mut self, _x: i32, _y: i32) -> bool {
        false
    }
}

/// A single line (or multi-line block) of text.
#[derive(Debug, Clone)]
pub struct Label {
    rect: Rect,
    text: String,
    font: BitmapFont,
    color: Color,
    align: Align,
    padding: i32,
}

impl Label {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            rect: Rect::ZERO,
            text: text.into(),
            font: BitmapFont::new(),
            color: Color::WHITE,
            align: Align::Left,
            padding: 0,
        }
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn with_align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn with_padding(mut self, padding: i32) -> Self {
        self.padding = padding.max(0);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    pub fn set_color(&mut self, color: Color) {
        self.color = color;
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }
}

impl View for Label {
    fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn draw(&self, target: &mut Bitmap) {
        let inner = self.rect.inset(self.padding);
        let (width, height) = self.font.measure_text(&self.text);
        let x = match self.align {
            Align::Left => inner.x,
            Align::Center => inner.x + (inner.width - width as i32) / 2,
            Align::Right => inner.right() - width as i32,
        };
        let y = inner.y + (inner.height - height as i32) / 2;
        self.font.draw_text(target, x, y, &self.text, self.color);
    }

    fn preferred_height(&self) -> i32 {
        self.font.line_height() as i32 + self.padding * 2
    }
}

/// A filled rectangle with an optional border.
#[derive(Debug, Clone)]
pub struct Panel {
    rect: Rect,
    background: Color,
    border: Option<Color>,
    border_width: i32,
    padding: i32,
}

impl Panel {
    pub fn new(background: Color) -> Self {
        Self {
            rect: Rect::ZERO,
            background,
            border: None,
            border_width: 1,
            padding: 0,
        }
    }

    pub fn with_border(mut self, color: Color, width: i32) -> Self {
        self.border = Some(color);
        self.border_width = width.max(0);
        self
    }

    pub fn with_padding(mut self, padding: i32) -> Self {
        self.padding = padding.max(0);
        self
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    pub fn content_rect(&self) -> Rect {
        let border = if self.border.is_some() {
            self.border_width
        } else {
            0
        };
        self.rect.inset(border + self.padding)
    }
}

impl View for Panel {
    fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn draw(&self, target: &mut Bitmap) {
        draw::fill_rect(target, self.rect, self.background);
        if let Some(border) = self.border {
            draw::stroke_rect(target, self.rect, border, self.border_width);
        }
    }
}

/// A clickable label with normal, hover/focus and pressed states.
#[derive(Debug, Clone)]
pub struct Button {
    rect: Rect,
    label: String,
    font: BitmapFont,
    padding: i32,
    enabled: bool,
    hovered: bool,
    pressed: bool,
    focused: bool,
    normal: Color,
    hover: Color,
    pressed_color: Color,
    text_color: Color,
    disabled_text: Color,
    border: Color,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            rect: Rect::ZERO,
            label: label.into(),
            font: BitmapFont::new(),
            padding: 6,
            enabled: true,
            hovered: false,
            pressed: false,
            focused: false,
            normal: Color::rgba(30, 38, 48, 220),
            hover: Color::rgba(60, 78, 96, 235),
            pressed_color: Color::rgba(95, 120, 145, 245),
            text_color: Color::WHITE,
            disabled_text: Color::GRAY,
            border: Color::rgba(140, 155, 170, 220),
        }
    }

    pub fn with_font(mut self, font: BitmapFont) -> Self {
        self.font = font;
        self
    }

    pub fn with_padding(mut self, padding: i32) -> Self {
        self.padding = padding.max(0);
        self
    }

    pub fn with_colors(mut self, normal: Color, hover: Color, pressed: Color, text: Color) -> Self {
        self.normal = normal;
        self.hover = hover;
        self.pressed_color = pressed;
        self.text_color = text;
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.hovered = false;
            self.pressed = false;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_hovered(&mut self, hovered: bool) {
        self.hovered = hovered && self.enabled;
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused && self.enabled;
    }

    pub fn set_pressed(&mut self, pressed: bool) {
        self.pressed = pressed && self.enabled;
    }

    pub fn reset(&mut self) {
        self.hovered = false;
        self.pressed = false;
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }
}

impl View for Button {
    fn layout(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn draw(&self, target: &mut Bitmap) {
        let background = if !self.enabled {
            self.normal.fade(0.55)
        } else if self.pressed {
            self.pressed_color
        } else if self.hovered || self.focused {
            self.hover
        } else {
            self.normal
        };
        draw::fill_rect(target, self.rect, background);
        draw::stroke_rect(target, self.rect, self.border, 1);

        let text_color = if self.enabled {
            self.text_color
        } else {
            self.disabled_text
        };
        let inner = self.rect.inset(self.padding);
        let (width, height) = self.font.measure_text(&self.label);
        let x = inner.x + (inner.width - width as i32) / 2;
        let y = inner.y + (inner.height - height as i32) / 2;
        self.font.draw_text(target, x, y, &self.label, text_color);
    }

    fn preferred_height(&self) -> i32 {
        self.font.line_height() as i32 + self.padding * 2
    }

    fn on_click(&mut self, x: i32, y: i32) -> bool {
        if !self.enabled || !self.rect.contains(x, y) {
            return false;
        }
        self.pressed = true;
        true
    }
}

/// A vertical list of widgets.
#[derive(Default)]
pub struct Container {
    rect: Rect,
    children: Vec<Box<dyn View>>,
    spacing: i32,
    row_height: Option<i32>,
    padding: i32,
}

impl Container {
    pub fn new(spacing: i32) -> Self {
        Self {
            rect: Rect::ZERO,
            children: Vec::new(),
            spacing: spacing.max(0),
            row_height: None,
            padding: 0,
        }
    }

    pub fn with_padding(mut self, padding: i32) -> Self {
        self.padding = padding.max(0);
        self
    }

    pub fn with_row_height(mut self, height: i32) -> Self {
        self.row_height = Some(height.max(0));
        self
    }

    pub fn add(&mut self, child: impl View + 'static) {
        self.children.push(Box::new(child));
    }

    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }
}

impl View for Container {
    fn layout(&mut self, rect: Rect) {
        self.rect = rect;
        let inner = rect.inset(self.padding);
        let mut y = inner.y;
        for child in &mut self.children {
            let height = self.row_height.unwrap_or_else(|| child.preferred_height());
            child.layout(Rect::new(inner.x, y, inner.width, height));
            y = y.saturating_add(height).saturating_add(self.spacing);
        }
    }

    fn draw(&self, target: &mut Bitmap) {
        for child in &self.children {
            child.draw(target);
        }
    }

    fn preferred_height(&self) -> i32 {
        if self.children.is_empty() {
            return self.padding * 2;
        }
        let content = if let Some(row_height) = self.row_height {
            row_height * self.children.len() as i32
                + self.spacing * (self.children.len() as i32 - 1)
        } else {
            self.children
                .iter()
                .map(|child| child.preferred_height())
                .sum::<i32>()
                + self.spacing * (self.children.len() as i32 - 1)
        };
        content + self.padding * 2
    }

    fn on_click(&mut self, x: i32, y: i32) -> bool {
        for child in &mut self.children {
            if child.on_click(x, y) {
                return true;
            }
        }
        false
    }
}

/// Alias that documents the intended use of [`Container`].
pub type VerticalList = Container;
