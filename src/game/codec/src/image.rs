//! Image decoding/encoding entry points.
//!
//! Replaces `Sources/Core/PngWriter.cpp` (pnglite), `SdlImageReader.cpp` (PNG
//! and JPEG loading through SDL_image), `JpegWriter.cpp` (jpge) and the TGA
//! codecs (`TargaReader.cpp`, `TargaWriter.cpp`).
//!
//! Decoded images use the `osp_core::bitmap::Bitmap` layout: 32-bit RGBA
//! pixels, row-major, X changing fastest, no row padding, rows stored
//! top-to-bottom. Encoding writes rows in that same order so that
//! `decode_image(encode_image(bitmap))` preserves every pixel (JPEG is lossy
//! and therefore only approximately).

use std::io::Cursor;
use std::path::Path;

use osp_core::bitmap::Bitmap;
use osp_core::{CoreError, CoreResult};

use crate::tga;

/// JPEG quality used by [`encode_image`], matching the C++ `core_jpegQuality`
/// default.
pub const DEFAULT_JPEG_QUALITY: u8 = 95;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Tga,
}

impl ImageFormat {
    /// Detects the format from a file extension (case-insensitive, with or
    /// without the leading dot).
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension
            .strip_prefix('.')
            .unwrap_or(extension)
            .to_ascii_lowercase();
        match extension.as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" | "jpe" => Some(Self::Jpeg),
            "tga" => Some(Self::Tga),
            _ => None,
        }
    }

    /// Detects the format from a path's extension, mirroring the extension
    /// checks of the C++ codecs.
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
    }

    /// Canonical extension, without the leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Tga => "tga",
        }
    }
}

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// Decodes an in-memory image in the given format.
pub fn decode_image(data: &[u8], format: ImageFormat) -> CoreResult<Bitmap> {
    match format {
        ImageFormat::Png => decode_png(data),
        ImageFormat::Jpeg => decode_jpeg(data),
        ImageFormat::Tga => tga::decode(data),
    }
}

/// Encodes a bitmap in the given format.
///
/// JPEG uses [`DEFAULT_JPEG_QUALITY`]; use [`encode_image_with_quality`] to
/// choose another quality. PNG and TGA are encoded losslessly.
pub fn encode_image(bitmap: &Bitmap, format: ImageFormat) -> CoreResult<Vec<u8>> {
    encode_image_with_quality(bitmap, format, DEFAULT_JPEG_QUALITY)
}

/// Encodes a bitmap in the given format with an explicit JPEG quality.
///
/// `jpeg_quality` must be between 1 and 100 (inclusive). It is ignored for
/// lossless formats.
pub fn encode_image_with_quality(
    bitmap: &Bitmap,
    format: ImageFormat,
    jpeg_quality: u8,
) -> CoreResult<Vec<u8>> {
    match format {
        ImageFormat::Png => encode_png(bitmap),
        ImageFormat::Jpeg => encode_jpeg(bitmap, jpeg_quality),
        ImageFormat::Tga => tga::encode(bitmap),
    }
}

/// Loads an image from a file, choosing the codec by file extension.
pub fn load_image(path: impl AsRef<Path>) -> CoreResult<Bitmap> {
    let path = path.as_ref();
    let format = ImageFormat::from_path(path).ok_or_else(|| {
        err(format!(
            "Bitmap codec not found for filename: {}",
            path.display()
        ))
    })?;
    let data = std::fs::read(path)?;
    decode_image(&data, format)
}

/// Saves an image to a file, choosing the codec by file extension.
pub fn save_image(path: impl AsRef<Path>, bitmap: &Bitmap) -> CoreResult<()> {
    let path = path.as_ref();
    let format = ImageFormat::from_path(path).ok_or_else(|| {
        err(format!(
            "Bitmap codec not found for filename: {}",
            path.display()
        ))
    })?;
    let data = encode_image(bitmap, format)?;
    std::fs::write(path, data)?;
    Ok(())
}

fn decode_png(data: &[u8]) -> CoreResult<Bitmap> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    // Expand palette and sub-byte grayscale images, and reduce 16-bit samples
    // to 8 bits, so that the conversion below only handles 8-bit output.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);

    let mut reader = decoder
        .read_info()
        .map_err(|e| err(format!("PNG decoder: {e}")))?;
    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| err("PNG decoder: image dimensions overflow"))?;
    let mut buffer = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|e| err(format!("PNG decoder: {e}")))?;

    let width = info.width as usize;
    let height = info.height as usize;
    let mut bitmap = Bitmap::new(width, height)?;
    let pixels = bitmap.pixels_mut();
    let bytes = &buffer[..info.buffer_size()];

    match info.color_type {
        png::ColorType::Grayscale => {
            if bytes.len() < width * height {
                return Err(err("PNG decoder: truncated pixel data"));
            }
            for (dst, &value) in pixels.iter_mut().zip(bytes.iter()) {
                *dst = u32::from_le_bytes([value, value, value, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for (dst, chunk) in pixels.iter_mut().zip(bytes.chunks_exact(2)) {
                let value = chunk[0];
                *dst = u32::from_le_bytes([value, value, value, chunk[1]]);
            }
        }
        png::ColorType::Rgb => {
            for (dst, chunk) in pixels.iter_mut().zip(bytes.chunks_exact(3)) {
                *dst = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], 255]);
            }
        }
        png::ColorType::Rgba => {
            for (dst, chunk) in pixels.iter_mut().zip(bytes.chunks_exact(4)) {
                *dst = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
        }
        png::ColorType::Indexed => {
            return Err(err(
                "PNG decoder: indexed image was not expanded to RGB/RGBA",
            ));
        }
    }

    Ok(bitmap)
}

fn encode_png(bitmap: &Bitmap) -> CoreResult<Vec<u8>> {
    let width = u32::try_from(bitmap.width())
        .map_err(|_| err("PNG encoder: image width does not fit in 32 bits"))?;
    let height = u32::try_from(bitmap.height())
        .map_err(|_| err("PNG encoder: image height does not fit in 32 bits"))?;

    let mut data = Vec::with_capacity(bitmap.pixels().len() * 4);
    for &pixel in bitmap.pixels() {
        data.extend_from_slice(&pixel.to_le_bytes());
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| err(format!("PNG encoder: {e}")))?;
        writer
            .write_image_data(&data)
            .map_err(|e| err(format!("PNG encoder: {e}")))?;
        writer
            .finish()
            .map_err(|e| err(format!("PNG encoder: {e}")))?;
    }
    Ok(out)
}

fn decode_jpeg(data: &[u8]) -> CoreResult<Bitmap> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(data));
    let raw = decoder
        .decode()
        .map_err(|e| err(format!("JPEG decoder: {e}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| err("JPEG decoder: missing frame information"))?;

    let width = info.width as usize;
    let height = info.height as usize;
    let mut bitmap = Bitmap::new(width, height)?;
    let pixels = bitmap.pixels_mut();

    match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            if raw.len() < width * height {
                return Err(err("JPEG decoder: truncated pixel data"));
            }
            for (dst, &value) in pixels.iter_mut().zip(raw.iter()) {
                *dst = u32::from_le_bytes([value, value, value, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for (dst, chunk) in pixels.iter_mut().zip(raw.chunks_exact(2)) {
                // The decoder emits native-endian 16-bit samples; keep the
                // high byte for the 8-bit bitmap.
                let value = (u16::from_ne_bytes([chunk[0], chunk[1]]) >> 8) as u8;
                *dst = u32::from_le_bytes([value, value, value, 255]);
            }
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            for (dst, chunk) in pixels.iter_mut().zip(raw.chunks_exact(3)) {
                *dst = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for (dst, chunk) in pixels.iter_mut().zip(raw.chunks_exact(4)) {
                let c = chunk[0] as u16;
                let m = chunk[1] as u16;
                let y = chunk[2] as u16;
                let k = chunk[3] as u16;
                let r = ((255 - c) * (255 - k) / 255) as u8;
                let g = ((255 - m) * (255 - k) / 255) as u8;
                let b = ((255 - y) * (255 - k) / 255) as u8;
                *dst = u32::from_le_bytes([r, g, b, 255]);
            }
        }
    }

    Ok(bitmap)
}

fn encode_jpeg(bitmap: &Bitmap, quality: u8) -> CoreResult<Vec<u8>> {
    if quality == 0 || quality > 100 {
        return Err(err(format!("Invalid JPEG quality: {quality}")));
    }

    let width = u16::try_from(bitmap.width())
        .map_err(|_| err("JPEG encoder: image width does not fit in 16 bits"))?;
    let height = u16::try_from(bitmap.height())
        .map_err(|_| err("JPEG encoder: image height does not fit in 16 bits"))?;

    // JPEG has no alpha channel; the encoder ignores it with `ColorType::Rgba`.
    let mut data = Vec::with_capacity(bitmap.pixels().len() * 4);
    for &pixel in bitmap.pixels() {
        data.extend_from_slice(&pixel.to_le_bytes());
    }

    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder
        .encode(&data, width, height, jpeg_encoder::ColorType::Rgba)
        .map_err(|e| err(format!("JPEG encoder: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bitmap() -> Bitmap {
        let mut bitmap = Bitmap::new(9, 7).unwrap();
        for y in 0..7 {
            for x in 0..9 {
                let r = (x * 25) as u8;
                let g = (y * 30) as u8;
                let b = ((x * 7 + y * 11) % 256) as u8;
                let a = 255 - (x * 3 + y * 5) as u8;
                bitmap
                    .set_pixel(x, y, u32::from_le_bytes([r, g, b, a]))
                    .unwrap();
            }
        }
        bitmap
    }

    #[test]
    fn png_roundtrip_pixels() {
        let bitmap = sample_bitmap();
        let encoded = encode_image(&bitmap, ImageFormat::Png).unwrap();
        assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = decode_image(&encoded, ImageFormat::Png).unwrap();
        assert_eq!(decoded.width(), bitmap.width());
        assert_eq!(decoded.height(), bitmap.height());
        assert_eq!(decoded.pixels(), bitmap.pixels());
    }

    #[test]
    fn tga_roundtrip_pixels() {
        let bitmap = sample_bitmap();
        let encoded = encode_image(&bitmap, ImageFormat::Tga).unwrap();
        let decoded = decode_image(&encoded, ImageFormat::Tga).unwrap();
        assert_eq!(decoded.pixels(), bitmap.pixels());
    }

    #[test]
    fn jpeg_roundtrip_is_close() {
        // A solid image survives JPEG encoding almost exactly.
        let mut bitmap = Bitmap::new(16, 16).unwrap();
        for pixel in bitmap.pixels_mut() {
            *pixel = u32::from_le_bytes([120, 60, 200, 255]);
        }
        let encoded = encode_image_with_quality(&bitmap, ImageFormat::Jpeg, 95).unwrap();
        assert_eq!(&encoded[..2], &[0xFF, 0xD8]);
        assert_eq!(&encoded[encoded.len() - 2..], &[0xFF, 0xD9]);

        let decoded = decode_image(&encoded, ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), 16);
        assert_eq!(decoded.height(), 16);
        for &pixel in decoded.pixels() {
            let [r, g, b, a] = pixel.to_le_bytes();
            assert_eq!(a, 255);
            assert!((r as i32 - 120).abs() <= 4, "r = {r}");
            assert!((g as i32 - 60).abs() <= 4, "g = {g}");
            assert!((b as i32 - 200).abs() <= 4, "b = {b}");
        }
    }

    #[test]
    fn png_grayscale_decodes_to_rgba() {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 2, 2);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0, 64, 128, 255]).unwrap();
            writer.finish().unwrap();
        }

        let decoded = decode_image(&out, ImageFormat::Png).unwrap();
        assert_eq!(decoded.get_pixel(0, 0).unwrap(), 0xFF000000);
        assert_eq!(decoded.get_pixel(1, 0).unwrap(), 0xFF404040);
        assert_eq!(decoded.get_pixel(0, 1).unwrap(), 0xFF808080);
        assert_eq!(decoded.get_pixel(1, 1).unwrap(), 0xFFFFFFFF);
    }

    #[test]
    fn format_detection_is_case_insensitive() {
        assert_eq!(ImageFormat::from_extension("PNG"), Some(ImageFormat::Png));
        assert_eq!(
            ImageFormat::from_path(Path::new("shot.JPEG")),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            ImageFormat::from_path(Path::new("texture.tga")),
            Some(ImageFormat::Tga)
        );
        assert_eq!(ImageFormat::from_extension("bmp"), None);
        assert_eq!(ImageFormat::from_path(Path::new("no_extension")), None);
    }

    #[test]
    fn unknown_extension_is_an_error() {
        assert!(load_image("/tmp/osp-codec-does-not-exist.bmp").is_err());
        assert!(save_image("/tmp/osp-codec-does-not-exist.bmp", &sample_bitmap()).is_err());
    }

    #[test]
    fn rejects_bad_jpeg_quality() {
        assert!(encode_image_with_quality(&sample_bitmap(), ImageFormat::Jpeg, 0).is_err());
        assert!(encode_image_with_quality(&sample_bitmap(), ImageFormat::Jpeg, 101).is_err());
    }
}
