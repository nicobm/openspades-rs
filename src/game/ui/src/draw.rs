//! Small drawing primitives shared by the font, widgets and HUD.
//!
//! All functions are clipping-safe: pixels outside the bitmap are ignored, so
//! callers can draw partially off-screen without pre-checking every rectangle.
//! Colours are blended when their alpha channel is below 255.

use osp_core::bitmap::Bitmap;

use crate::view::{Color, Rect};

/// Writes or blends a single pixel, ignoring out-of-bounds coordinates.
pub(crate) fn blend_pixel(bitmap: &mut Bitmap, x: i32, y: i32, color: Color) {
    if x < 0 || y < 0 || x as usize >= bitmap.width() || y as usize >= bitmap.height() {
        return;
    }
    if color.a == 0 {
        return;
    }
    if color.a == 255 {
        let _ = bitmap.set_pixel(x, y, color.to_u32());
        return;
    }

    let Ok(destination) = bitmap.get_pixel(x, y) else {
        return;
    };
    let [dr, dg, db, da] = destination.to_le_bytes();
    let src_a = color.a as u32;
    let inverse = 255 - src_a;

    let red = (color.r as u32 * src_a + dr as u32 * inverse) / 255;
    let green = (color.g as u32 * src_a + dg as u32 * inverse) / 255;
    let blue = (color.b as u32 * src_a + db as u32 * inverse) / 255;
    let alpha = src_a + (da as u32 * inverse) / 255;

    let _ = bitmap.set_pixel(
        x,
        y,
        Color::new(red as u8, green as u8, blue as u8, alpha as u8).to_u32(),
    );
}

/// Fills an axis-aligned rectangle. Negative dimensions are treated as empty.
pub(crate) fn fill_rect(bitmap: &mut Bitmap, rect: Rect, color: Color) {
    if rect.width <= 0 || rect.height <= 0 {
        return;
    }
    let right = rect.x.saturating_add(rect.width);
    let bottom = rect.y.saturating_add(rect.height);
    for y in rect.y..bottom {
        for x in rect.x..right {
            blend_pixel(bitmap, x, y, color);
        }
    }
}

/// Draws the outline of a rectangle with the given thickness.
pub(crate) fn stroke_rect(bitmap: &mut Bitmap, rect: Rect, color: Color, thickness: i32) {
    if thickness <= 0 || rect.width <= 0 || rect.height <= 0 {
        return;
    }
    let t = thickness.min(rect.width).min(rect.height);
    fill_rect(bitmap, Rect::new(rect.x, rect.y, rect.width, t), color);
    fill_rect(
        bitmap,
        Rect::new(rect.x, rect.bottom() - t, rect.width, t),
        color,
    );
    fill_rect(bitmap, Rect::new(rect.x, rect.y, t, rect.height), color);
    fill_rect(
        bitmap,
        Rect::new(rect.right() - t, rect.y, t, rect.height),
        color,
    );
}
