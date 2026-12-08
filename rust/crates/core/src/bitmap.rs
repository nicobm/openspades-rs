//! Port of `Sources/Core/Bitmap.h`.
//!
//! Pixels are stored row-major, with the X coordinate changing fastest, no
//! padding between rows, and one `u32` per pixel in RGBA order (the same
//! layout as the C++ implementation).
//!
//! Image codecs live in `osp-codec`; this type only owns and manipulates the
//! pixel buffer.

use crate::error::{CoreError, CoreResult};

const MAX_DIMENSION: usize = 16384;

#[derive(Debug, Clone)]
pub struct Bitmap {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

impl Bitmap {
    /// Constructs an owned bitmap image of the specified size.
    ///
    /// The initial content is zeroed (the original leaves it undefined).
    pub fn new(width: usize, height: usize) -> CoreResult<Self> {
        if width == 0 || height == 0 {
            return Err(raise(format!("Invalid bitmap size: {width}x{height}")));
        }
        if width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(raise(format!("Bitmap size is too large: {width}x{height}")));
        }
        let count = width
            .checked_mul(height)
            .ok_or_else(|| raise("Bitmap size overflow"))?;
        Ok(Self {
            width,
            height,
            pixels: vec![0u32; count],
        })
    }

    /// Constructs a bitmap from an existing pixel buffer.
    pub fn from_pixels(width: usize, height: usize, pixels: Vec<u32>) -> CoreResult<Self> {
        if width == 0 || height == 0 {
            return Err(raise(format!("Invalid bitmap size: {width}x{height}")));
        }
        let expected = width
            .checked_mul(height)
            .ok_or_else(|| raise("Bitmap size overflow"))?;
        if pixels.len() != expected {
            return Err(raise(format!(
                "Invalid pixel buffer size: expected {expected}, got {}",
                pixels.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    fn index(&self, x: i32, y: i32) -> CoreResult<usize> {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return Err(raise(format!(
                "Pixel ({x}, {y}) is out of bounds of bitmap of size {}x{}",
                self.width, self.height
            )));
        }
        Ok(y as usize * self.width + x as usize)
    }

    pub fn get_pixel(&self, x: i32, y: i32) -> CoreResult<u32> {
        Ok(self.pixels[self.index(x, y)?])
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, color: u32) -> CoreResult<()> {
        let index = self.index(x, y)?;
        self.pixels[index] = color;
        Ok(())
    }

    /// Returns a deep copy of this bitmap.
    pub fn clone_bitmap(&self) -> Self {
        self.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_roundtrip() {
        let mut b = Bitmap::new(4, 3).unwrap();
        b.set_pixel(2, 1, 0x11223344).unwrap();
        assert_eq!(b.get_pixel(2, 1).unwrap(), 0x11223344);
        assert!(b.get_pixel(4, 0).is_err());
        assert!(Bitmap::new(0, 1).is_err());
    }

    #[test]
    fn row_major_layout() {
        let mut b = Bitmap::new(2, 2).unwrap();
        b.set_pixel(1, 0, 1).unwrap();
        b.set_pixel(0, 1, 2).unwrap();
        assert_eq!(b.pixels(), &[0, 1, 2, 0]);
    }
}
