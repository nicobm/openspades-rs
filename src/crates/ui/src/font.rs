//! A code-defined 5x7 bitmap font.
//!
//! The glyph table lives in this file; no font file is read at runtime. The
//! renderer handles printable ASCII (U+0020 through U+007E), treats `\n` as a
//! line break, and draws a box glyph for every other Unicode scalar.

use osp_core::bitmap::Bitmap;

use crate::draw;
use crate::view::Color;

/// Width of one glyph in font pixels.
pub const GLYPH_WIDTH: usize = 5;
/// Height of one glyph in font pixels.
pub const GLYPH_HEIGHT: usize = 7;
/// Gap between glyphs in font pixels.
pub const GLYPH_SPACING: usize = 1;
/// Gap between lines in font pixels.
pub const LINE_GAP: usize = 2;

const GLYPH_COUNT: usize = 96;
const FALLBACK_INDEX: usize = GLYPH_COUNT - 1;

const fn parse_row(pattern: &str) -> u8 {
    let bytes = pattern.as_bytes();
    let mut value = 0u8;
    let mut column = 0;
    while column < GLYPH_WIDTH {
        if bytes[column] == b'#' {
            value |= 1 << (GLYPH_WIDTH - 1 - column);
        }
        column += 1;
    }
    value
}

const fn glyph(rows: [&str; GLYPH_HEIGHT]) -> [u8; GLYPH_HEIGHT] {
    let mut result = [0u8; GLYPH_HEIGHT];
    let mut row = 0;
    while row < GLYPH_HEIGHT {
        result[row] = parse_row(rows[row]);
        row += 1;
    }
    result
}

/// The complete glyph table, indexed by `char_code - 0x20`.
///
/// The last entry is the fallback glyph for non-ASCII characters.
#[rustfmt::skip]
const GLYPHS: [[u8; GLYPH_HEIGHT]; GLYPH_COUNT] = [
    glyph([".....", ".....", ".....", ".....", ".....", ".....", "....."]), // space
    glyph(["..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#.."]), // !
    glyph([".#.#.", ".#.#.", ".....", ".....", ".....", ".....", "....."]), // "
    glyph([".#.#.", ".#.#.", "#####", ".#.#.", "#####", ".#.#.", ".#.#."]), // #
    glyph(["..#..", ".####", "#.#..", ".###.", "..#.#", "####.", "..#.."]), // $
    glyph(["##...", "##..#", "...#.", "..#..", ".#...", "#..##", "...##"]), // %
    glyph([".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#"]), // &
    glyph(["..#..", "..#..", ".....", ".....", ".....", ".....", "....."]), // '
    glyph(["...#.", "..#..", ".#...", ".#...", ".#...", "..#..", "...#."]), // (
    glyph([".#...", "..#..", "...#.", "...#.", "...#.", "..#..", ".#..."]), // )
    glyph([".....", "..#..", "#.#.#", ".###.", "#.#.#", "..#..", "....."]), // *
    glyph([".....", "..#..", "..#..", "#####", "..#..", "..#..", "....."]), // +
    glyph([".....", ".....", ".....", ".....", "..#..", "..#..", ".#..."]), // ,
    glyph([".....", ".....", ".....", "#####", ".....", ".....", "....."]), // -
    glyph([".....", ".....", ".....", ".....", ".....", "..#..", "..#.."]), // .
    glyph(["....#", "...#.", "...#.", "..#..", ".#...", ".#...", "#...."]), // /
    glyph([".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."]), // 0
    glyph(["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."]), // 1
    glyph([".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"]), // 2
    glyph(["#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###."]), // 3
    glyph(["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."]), // 4
    glyph(["#####", "#....", "####.", "....#", "....#", "#...#", ".###."]), // 5
    glyph(["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."]), // 6
    glyph(["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."]), // 7
    glyph([".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."]), // 8
    glyph([".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."]), // 9
    glyph([".....", "..#..", "..#..", ".....", "..#..", "..#..", "....."]), // :
    glyph([".....", "..#..", "..#..", ".....", "..#..", "..#..", ".#..."]), // ;
    glyph(["...#.", "..#..", ".#...", "#....", ".#...", "..#..", "...#."]), // <
    glyph([".....", ".....", "#####", ".....", "#####", ".....", "....."]), // =
    glyph([".#...", "..#..", "...#.", "....#", "...#.", "..#..", ".#..."]), // >
    glyph([".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#.."]), // ?
    glyph([".###.", "#...#", "#.###", "#.#.#", "#.###", "#....", ".###."]), // @
    glyph([".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"]), // A
    glyph(["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."]), // B
    glyph([".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."]), // C
    glyph(["###..", "#..#.", "#...#", "#...#", "#...#", "#..#.", "###.."]), // D
    glyph(["#####", "#....", "#....", "####.", "#....", "#....", "#####"]), // E
    glyph(["#####", "#....", "#....", "####.", "#....", "#....", "#...."]), // F
    glyph([".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###."]), // G
    glyph(["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"]), // H
    glyph([".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."]), // I
    glyph(["....#", "....#", "....#", "....#", "#...#", "#...#", ".###."]), // J
    glyph(["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"]), // K
    glyph(["#....", "#....", "#....", "#....", "#....", "#....", "#####"]), // L
    glyph(["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"]), // M
    glyph(["#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#"]), // N
    glyph([".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."]), // O
    glyph(["####.", "#...#", "#...#", "####.", "#....", "#....", "#...."]), // P
    glyph([".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#"]), // Q
    glyph(["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"]), // R
    glyph([".####", "#....", "#....", ".###.", "....#", "....#", "####."]), // S
    glyph(["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."]), // T
    glyph(["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."]), // U
    glyph(["#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#.."]), // V
    glyph(["#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#"]), // W
    glyph(["#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#"]), // X
    glyph(["#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#.."]), // Y
    glyph(["#####", "....#", "...#.", "..#..", ".#...", "#....", "#####"]), // Z
    glyph([".###.", ".#...", ".#...", ".#...", ".#...", ".#...", ".###."]), // [
    glyph(["#....", ".#...", ".#...", "..#..", "...#.", "...#.", "....#"]), // backslash
    glyph([".###.", "...#.", "...#.", "...#.", "...#.", "...#.", ".###."]), // ]
    glyph(["..#..", ".#.#.", "#...#", ".....", ".....", ".....", "....."]), // ^
    glyph([".....", ".....", ".....", ".....", ".....", ".....", "#####"]), // _
    glyph([".#...", "..#..", ".....", ".....", ".....", ".....", "....."]), // `
    glyph([".....", ".....", ".###.", "....#", ".####", "#...#", ".####"]), // a
    glyph(["#....", "#....", "####.", "#...#", "#...#", "#...#", "####."]), // b
    glyph([".....", ".....", ".###.", "#....", "#....", "#...#", ".###."]), // c
    glyph(["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####"]), // d
    glyph([".....", ".....", ".###.", "#...#", "#####", "#....", ".###."]), // e
    glyph(["..##.", ".#..#", ".#...", "####.", ".#...", ".#...", ".#..."]), // f
    glyph([".....", ".####", "#...#", "#...#", ".####", "....#", ".###."]), // g
    glyph(["#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#"]), // h
    glyph(["..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###."]), // i
    glyph(["...#.", ".....", "..##.", "...#.", "...#.", "#..#.", ".##.."]), // j
    glyph(["#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#."]), // k
    glyph([".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."]), // l
    glyph([".....", ".....", "##.#.", "#.#.#", "#.#.#", "#.#.#", "#.#.#"]), // m
    glyph([".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#"]), // n
    glyph([".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###."]), // o
    glyph([".....", ".....", "####.", "#...#", "#...#", "####.", "#...."]), // p
    glyph([".....", ".....", ".####", "#...#", "#...#", ".####", "....#"]), // q
    glyph([".....", ".....", "#.##.", "##..#", "#....", "#....", "#...."]), // r
    glyph([".....", ".....", ".####", "#....", ".###.", "....#", "####."]), // s
    glyph([".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##."]), // t
    glyph([".....", ".....", "#...#", "#...#", "#...#", "#...#", ".####"]), // u
    glyph([".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#.."]), // v
    glyph([".....", ".....", "#...#", "#...#", "#.#.#", "#.#.#", ".#.#."]), // w
    glyph([".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#"]), // x
    glyph([".....", "#...#", "#...#", "#...#", ".####", "....#", ".###."]), // y
    glyph([".....", ".....", "#####", "...#.", "..#..", ".#...", "#####"]), // z
    glyph(["...#.", "..#..", "..#..", ".#...", "..#..", "..#..", "...#."]), // {
    glyph(["..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."]), // |
    glyph([".#...", "..#..", "..#..", "...#.", "..#..", "..#..", ".#..."]), // }
    glyph([".....", ".....", ".#...", "#.#.#", "...#.", ".....", "....."]), // ~
    glyph(["#####", "#...#", "#.#.#", "#...#", "#.#.#", "#...#", "#####"]), // fallback
];

/// Returns the table index used for `ch`.
///
/// Printable ASCII maps directly to its glyph. Control characters use the
/// space glyph (line breaks are handled before this function is called), and
/// every other scalar uses the fallback box glyph.
pub fn glyph_index(ch: char) -> usize {
    let code = ch as u32;
    if (0x20..=0x7e).contains(&code) {
        (code - 0x20) as usize
    } else if code < 0x20 {
        0
    } else {
        FALLBACK_INDEX
    }
}

/// Returns the raw 5x7 bitmap rows for `ch`.
pub fn glyph_rows(ch: char) -> [u8; GLYPH_HEIGHT] {
    GLYPHS[glyph_index(ch)]
}

/// A bitmap font with an integer pixel scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmapFont {
    scale: usize,
}

impl Default for BitmapFont {
    fn default() -> Self {
        Self::new()
    }
}

impl BitmapFont {
    /// Creates a font at 1x scale.
    pub const fn new() -> Self {
        Self { scale: 1 }
    }

    /// Creates a font at the given integer scale. A scale of zero is treated as
    /// one so the font always has a visible size.
    pub const fn with_scale(scale: usize) -> Self {
        Self {
            scale: if scale == 0 { 1 } else { scale },
        }
    }

    pub const fn scale(&self) -> usize {
        self.scale
    }

    pub const fn glyph_width(&self) -> usize {
        GLYPH_WIDTH * self.scale
    }

    pub const fn glyph_height(&self) -> usize {
        GLYPH_HEIGHT * self.scale
    }

    /// Distance from one glyph origin to the next on the same line.
    pub const fn advance(&self) -> usize {
        (GLYPH_WIDTH + GLYPH_SPACING) * self.scale
    }

    /// Distance from one line origin to the next.
    pub const fn line_height(&self) -> usize {
        (GLYPH_HEIGHT + LINE_GAP) * self.scale
    }

    const fn line_gap(&self) -> usize {
        LINE_GAP * self.scale
    }

    /// Returns the raw rows for `ch`, independent of the font scale.
    pub fn glyph(&self, ch: char) -> [u8; GLYPH_HEIGHT] {
        glyph_rows(ch)
    }

    /// Measures text in pixels.
    ///
    /// The width excludes the spacing after the final glyph of each line; the
    /// height is the visible glyph height plus any inter-line gaps. Empty text
    /// measures as `(0, 0)`.
    pub fn measure_text(&self, text: &str) -> (usize, usize) {
        let advance = self.advance();
        let spacing = self.scale;
        let mut line_width = 0usize;
        let mut max_width = 0usize;
        let mut newlines = 0usize;
        let mut has_content = false;

        for ch in text.chars() {
            if ch == '\n' {
                max_width = max_width.max(line_width);
                line_width = 0;
                newlines += 1;
                has_content = true;
            } else if ch != '\r' {
                line_width = line_width.saturating_add(advance);
                has_content = true;
            }
        }
        max_width = max_width.max(line_width);

        if !has_content {
            return (0, 0);
        }

        let lines = newlines + 1;
        let width = max_width.saturating_sub(spacing);
        let height = lines * self.glyph_height() + (lines - 1) * self.line_gap();
        (width, height)
    }

    /// Draws text with its top-left origin at `(x, y)`.
    ///
    /// Newlines start a new line at the original `x`. Pixels are clipped to the
    /// bitmap, and colours with alpha are blended with what is already there.
    pub fn draw_text(&self, target: &mut Bitmap, x: i32, y: i32, text: &str, color: Color) {
        let scale = self.scale as i32;
        let advance = self.advance() as i32;
        let line_advance = self.line_height() as i32;
        let mut pen_x = x;
        let mut pen_y = y;

        for ch in text.chars() {
            match ch {
                '\n' => {
                    pen_x = x;
                    pen_y = pen_y.saturating_add(line_advance);
                }
                '\r' => {}
                _ => {
                    let rows = self.glyph(ch);
                    for (row_index, row) in rows.iter().enumerate() {
                        for column in 0..GLYPH_WIDTH {
                            if row & (1 << (GLYPH_WIDTH - 1 - column)) == 0 {
                                continue;
                            }
                            let pixel_x = pen_x + column as i32 * scale;
                            let pixel_y = pen_y + row_index as i32 * scale;
                            draw::fill_rect(
                                target,
                                crate::view::Rect::new(pixel_x, pixel_y, scale, scale),
                                color,
                            );
                        }
                    }
                    pen_x = pen_x.saturating_add(advance);
                }
            }
        }
    }
}

/// Measures `text` with the default 1x font.
pub fn measure_text(text: &str) -> (usize, usize) {
    BitmapFont::new().measure_text(text)
}

/// Draws `text` with the default 1x font.
pub fn draw_text(bitmap: &mut Bitmap, x: i32, y: i32, text: &str, color: Color) {
    BitmapFont::new().draw_text(bitmap, x, y, text, color);
}
