//! Hand-written Truevision TGA reader/writer.
//!
//! This replaces `Sources/Core/TargaReader.cpp` and
//! `Sources/Core/TargaWriter.cpp` (which in turn derived from Emil Mikulic's
//! `targa.c`). Pixel data crosses this module as OpenSpades RGBA `u32` pixels;
//! TGA files store BGR(A), so the channels are swapped on the way in and out.
//!
//! The reader supports the uncompressed true-color (type 2), uncompressed
//! grayscale (type 3), RLE true-color (type 10) and RLE grayscale (type 11)
//! images the original reader handled. Color-mapped images are rejected just
//! like the C++ reader rejected them.

use osp_core::bitmap::Bitmap;
use osp_core::{CoreError, CoreResult};

const HEADER_SIZE: usize = 18;

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn read_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

#[derive(Debug, Clone, Copy)]
struct Header {
    id_length: usize,
    color_map_type: u8,
    image_type: u8,
    width: usize,
    height: usize,
    pixel_size: u8,
    attributes: u8,
}

impl Header {
    fn parse(data: &[u8]) -> CoreResult<Self> {
        if data.len() < HEADER_SIZE {
            return Err(err("LoadTGA: header too short"));
        }

        let width = read_u16(data, 12) as usize;
        let height = read_u16(data, 14) as usize;
        if width == 0 || height == 0 {
            return Err(err("LoadTGA: invalid image size"));
        }

        Ok(Self {
            id_length: data[0] as usize,
            color_map_type: data[1],
            image_type: data[2],
            width,
            height,
            pixel_size: data[16],
            attributes: data[17],
        })
    }

    fn is_rle(self) -> bool {
        self.image_type == 10 || self.image_type == 11
    }

    fn is_grayscale(self) -> bool {
        self.image_type == 3 || self.image_type == 11
    }

    fn is_top_to_bottom(self) -> bool {
        self.attributes & 0x20 != 0
    }

    fn is_right_to_left(self) -> bool {
        self.attributes & 0x10 != 0
    }

    fn attribute_bits(self) -> u8 {
        self.attributes & 0x0F
    }
}

/// Decodes a TGA image into a bitmap.
pub fn decode(data: &[u8]) -> CoreResult<Bitmap> {
    let header = Header::parse(data)?;

    if header.image_type != 2
        && header.image_type != 3
        && header.image_type != 10
        && header.image_type != 11
    {
        return Err(err(format!(
            "LoadTGA: only types 2/3/10/11 are supported (got type {})",
            header.image_type
        )));
    }
    if header.color_map_type != 0 {
        return Err(err("LoadTGA: color-mapped images are not supported"));
    }
    if header.is_grayscale() {
        if header.pixel_size != 8 {
            return Err(err(format!(
                "LoadTGA: grayscale images must be 8 bpp (got {})",
                header.pixel_size
            )));
        }
    } else if header.pixel_size != 24
        && header.pixel_size != 32
        && header.pixel_size != 16
        && header.pixel_size != 15
    {
        return Err(err(format!(
            "LoadTGA: only 15/16/24/32 bpp true-color images are supported (got {})",
            header.pixel_size
        )));
    }

    let mut bitmap = Bitmap::new(header.width, header.height)?;
    let total_pixels = header
        .width
        .checked_mul(header.height)
        .ok_or_else(|| err("LoadTGA: image size overflow"))?;

    let mut pos = HEADER_SIZE
        .checked_add(header.id_length)
        .ok_or_else(|| err("LoadTGA: header too short"))?;
    if pos > data.len() {
        return Err(err("LoadTGA: header too short"));
    }

    let bytes_per_pixel = (header.pixel_size as usize + 7) / 8;
    let mut stored_index = 0usize;

    let store = |stored_index: usize, pixel: u32, bitmap: &mut Bitmap| {
        let (x, y) = stored_coordinates(&header, stored_index);
        bitmap.pixels_mut()[y * header.width + x] = pixel;
    };

    if header.is_rle() {
        while stored_index < total_pixels {
            let packet_header = *data
                .get(pos)
                .ok_or_else(|| err("LoadTGA: file truncated"))?;
            pos += 1;

            let count = (packet_header & 0x7F) as usize + 1;
            if packet_header & 0x80 != 0 {
                // Run-length packet: one pixel repeated `count` times.
                let pixel = read_pixel(data, &mut pos, &header, bytes_per_pixel)?;
                for _ in 0..count {
                    if stored_index >= total_pixels {
                        return Err(err("LoadTGA: RLE packet overruns the image"));
                    }
                    store(stored_index, pixel, &mut bitmap);
                    stored_index += 1;
                }
            } else {
                // Raw packet: `count` literal pixels.
                for _ in 0..count {
                    if stored_index >= total_pixels {
                        return Err(err("LoadTGA: RLE packet overruns the image"));
                    }
                    let pixel = read_pixel(data, &mut pos, &header, bytes_per_pixel)?;
                    store(stored_index, pixel, &mut bitmap);
                    stored_index += 1;
                }
            }
        }
    } else {
        for stored_index in 0..total_pixels {
            let pixel = read_pixel(data, &mut pos, &header, bytes_per_pixel)?;
            store(stored_index, pixel, &mut bitmap);
        }
    }

    Ok(bitmap)
}

fn stored_coordinates(header: &Header, stored_index: usize) -> (usize, usize) {
    let sx = stored_index % header.width;
    let sy = stored_index / header.width;
    let x = if header.is_right_to_left() {
        header.width - 1 - sx
    } else {
        sx
    };
    let y = if header.is_top_to_bottom() {
        sy
    } else {
        header.height - 1 - sy
    };
    (x, y)
}

fn read_pixel(
    data: &[u8],
    pos: &mut usize,
    header: &Header,
    bytes_per_pixel: usize,
) -> CoreResult<u32> {
    let end = pos
        .checked_add(bytes_per_pixel)
        .ok_or_else(|| err("LoadTGA: file truncated"))?;
    let bytes = data
        .get(*pos..end)
        .ok_or_else(|| err("LoadTGA: file truncated"))?;
    *pos = end;

    let rgba = if header.is_grayscale() {
        let value = bytes[0];
        [value, value, value, 255]
    } else {
        match header.pixel_size {
            15 | 16 => {
                let value = u16::from_le_bytes([bytes[0], bytes[1]]);
                let expand = |v: u16| (((v & 0x1F) << 3) | ((v & 0x1F) >> 2)) as u8;
                let r = expand(value);
                let g = expand(value >> 5);
                let b = expand(value >> 10);
                let a = if header.attribute_bits() > 0 {
                    if value & 0x8000 != 0 {
                        255
                    } else {
                        0
                    }
                } else {
                    255
                };
                [r, g, b, a]
            }
            24 => [bytes[2], bytes[1], bytes[0], 255],
            32 => [bytes[2], bytes[1], bytes[0], bytes[3]],
            _ => {
                return Err(err(format!(
                    "LoadTGA: illegal pixel_size '{}'",
                    header.pixel_size
                )))
            }
        }
    };

    Ok(u32::from_le_bytes(rgba))
}

/// Encodes a bitmap as an uncompressed 32-bit true-color TGA.
///
/// The image is written top-down (image descriptor bit 5), which avoids the
/// vertical flip the original bottom-up writer needed on the read side.
pub fn encode(bitmap: &Bitmap) -> CoreResult<Vec<u8>> {
    let width = u16::try_from(bitmap.width())
        .map_err(|_| err("TGA exporter: image width does not fit in 16 bits"))?;
    let height = u16::try_from(bitmap.height())
        .map_err(|_| err("TGA exporter: image height does not fit in 16 bits"))?;

    let pixel_count = bitmap.pixels().len();
    let mut out = Vec::with_capacity(HEADER_SIZE + pixel_count * 4 + 26);

    out.push(0); // image ID length
    out.push(0); // color map type: absent
    out.push(2); // image type: uncompressed true-color
    out.extend_from_slice(&[0, 0, 0, 0, 0]); // color map specification
    out.extend_from_slice(&0u16.to_le_bytes()); // x origin
    out.extend_from_slice(&0u16.to_le_bytes()); // y origin
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.push(32); // pixel depth
    out.push(0x28); // 8 attribute bits, top-to-bottom

    for &pixel in bitmap.pixels() {
        let [r, g, b, a] = pixel.to_le_bytes();
        out.extend_from_slice(&[b, g, r, a]);
    }

    // TGA 2.0 footer: extension area offset, developer directory offset, and
    // the signature. The original writer appended the same 26 bytes.
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(b"TRUEVISION-XFILE.\0");

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bitmap() -> Bitmap {
        let mut bitmap = Bitmap::new(4, 3).unwrap();
        for y in 0..3 {
            for x in 0..4 {
                let r = (x * 40) as u8;
                let g = (y * 70) as u8;
                let b = ((x + y) * 20) as u8;
                let a = 255 - (x * 10 + y * 5) as u8;
                bitmap
                    .set_pixel(x as i32, y as i32, u32::from_le_bytes([r, g, b, a]))
                    .unwrap();
            }
        }
        bitmap
    }

    #[test]
    fn roundtrip_pixels() {
        let bitmap = sample_bitmap();
        let encoded = encode(&bitmap).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded.width(), bitmap.width());
        assert_eq!(decoded.height(), bitmap.height());
        assert_eq!(decoded.pixels(), bitmap.pixels());
    }

    #[test]
    fn decodes_bottom_up_rle() {
        // 2x2 bottom-up 24-bit RLE image:
        // row 0 (bottom): red, green; row 1 (top): blue, white.
        let data: &[u8] = &[
            0, 0, 10, // header: no ID, no cmap, RLE true-color
            0, 0, 0, 0, 0, // cmap spec
            0, 0, 0, 0, // origins
            2, 0, 2, 0, // 2x2
            24, 0, // 24 bpp, bottom-up
            1, 0, 0, 255, 0, 255, 0, // raw packet: red, green
            1, 255, 0, 0, 255, 255, 255, // raw packet: blue, white
        ];
        let decoded = decode(data).unwrap();
        assert_eq!(decoded.get_pixel(0, 1).unwrap(), 0xFF0000FF);
        assert_eq!(decoded.get_pixel(1, 1).unwrap(), 0xFF00FF00);
        assert_eq!(decoded.get_pixel(0, 0).unwrap(), 0xFFFF0000);
    }

    #[test]
    fn rejects_color_mapped() {
        let data = [0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 8, 0];
        assert!(decode(&data).is_err());
    }
}
