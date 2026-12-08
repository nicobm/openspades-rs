//! Port of `Sources/Core/VoxelModel.h` / `VoxelModel.cpp`.
//!
//! Solid voxels are stored as one bit per `z` in a `u64` per `(x, y)` span,
//! and colors as one `u32` per voxel (lower 24 bits: color, upper 8 bits:
//! material ID). The KV6 loader and the hollow-fill algorithm are kept
//! byte-for-byte equivalent.

use std::io::Read;

use crate::error::{CoreError, CoreResult};
use crate::math::{IntVector3, Vector3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MaterialType {
    Default = 0,
    Emissive = 1,
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[derive(Debug, Clone)]
pub struct VoxelModel {
    origin: Vector3,
    width: usize,
    height: usize,
    depth: usize,
    /// `width * height` entries, bit `z` set means solid.
    solid_bits: Vec<u64>,
    /// `width * height * depth` entries.
    colors: Vec<u32>,
}

impl VoxelModel {
    /// Constructs an empty voxel model of the specified size.
    pub fn new(width: usize, height: usize, depth: usize) -> CoreResult<Self> {
        if width < 1 || height < 1 || depth < 1 || width > 4096 || height > 4096 {
            return Err(raise(format!(
                "Invalid dimension: {width}x{height}x{depth}"
            )));
        }
        if depth > 64 {
            return Err(raise("Voxel model with depth > 64 is not supported."));
        }
        Ok(Self {
            origin: Vector3::zero(),
            width,
            height,
            depth,
            solid_bits: vec![0u64; width * height],
            colors: vec![0u32; width * height * depth],
        })
    }

    fn validate_span(&self, x: i32, y: i32) -> CoreResult<()> {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return Err(raise(format!(
                "Span ({x}, {y}, :) is out of bounds of voxel model of size {}x{}x{}",
                self.width, self.height, self.depth
            )));
        }
        Ok(())
    }

    fn validate_point(&self, x: i32, y: i32, z: i32) -> CoreResult<()> {
        if x < 0
            || y < 0
            || z < 0
            || x as usize >= self.width
            || y as usize >= self.height
            || z as usize >= self.depth
        {
            return Err(raise(format!(
                "Point ({x}, {y}, {z}) is out of bounds of voxel model of size {}x{}x{}",
                self.width, self.height, self.depth
            )));
        }
        Ok(())
    }

    pub fn solid_bits_at_unchecked(&self, x: usize, y: usize) -> u64 {
        self.solid_bits[x + y * self.width]
    }

    pub fn set_solid_bits_at_unchecked(&mut self, x: usize, y: usize, bits: u64) {
        self.solid_bits[x + y * self.width] = bits;
    }

    pub fn solid_bits_at(&self, x: i32, y: i32) -> CoreResult<u64> {
        self.validate_span(x, y)?;
        Ok(self.solid_bits_at_unchecked(x as usize, y as usize))
    }

    pub fn color_unchecked(&self, x: usize, y: usize, z: usize) -> u32 {
        self.colors[(x + y * self.width) * self.depth + z]
    }

    pub fn set_color_unchecked(&mut self, x: usize, y: usize, z: usize, color: u32) {
        self.colors[(x + y * self.width) * self.depth + z] = color;
    }

    pub fn color(&self, x: i32, y: i32, z: i32) -> CoreResult<u32> {
        self.validate_point(x, y, z)?;
        Ok(self.color_unchecked(x as usize, y as usize, z as usize))
    }

    pub fn set_color(&mut self, x: i32, y: i32, z: i32, color: u32) -> CoreResult<()> {
        self.validate_point(x, y, z)?;
        self.set_color_unchecked(x as usize, y as usize, z as usize, color);
        Ok(())
    }

    /// Returns false for out-of-bounds voxels.
    pub fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        if x < 0
            || y < 0
            || z < 0
            || x as usize >= self.width
            || y as usize >= self.height
            || z as usize >= self.depth
        {
            return false;
        }
        let bits = self.solid_bits_at_unchecked(x as usize, y as usize);
        (bits >> z) & 1 != 0
    }

    pub fn set_air(&mut self, x: i32, y: i32, z: i32) -> CoreResult<()> {
        self.validate_point(x, y, z)?;
        let mask = 1u64 << z;
        let bits = self.solid_bits_at_unchecked(x as usize, y as usize) & !mask;
        self.set_solid_bits_at_unchecked(x as usize, y as usize, bits);
        Ok(())
    }

    pub fn set_solid(&mut self, x: i32, y: i32, z: i32, color: u32) -> CoreResult<()> {
        // `set_color` validates z, so the shift below cannot go out of range.
        self.set_color(x, y, z, color)?;
        let mask = 1u64 << z;
        let bits = self.solid_bits_at_unchecked(x as usize, y as usize) | mask;
        self.set_solid_bits_at_unchecked(x as usize, y as usize, bits);
        Ok(())
    }

    pub fn origin(&self) -> Vector3 {
        self.origin
    }
    pub fn set_origin(&mut self, v: Vector3) {
        self.origin = v;
    }
    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Replaces the material ID of every voxel.
    pub fn force_material(&mut self, material: MaterialType) {
        let m = (material as u32) << 24;
        for c in &mut self.colors {
            *c = (*c & 0xffffff) | m;
        }
    }

    /// Fills enclosed hollow spaces with solid voxels.
    pub fn hollow_fill(&mut self) {
        let (w, h, d) = (self.width, self.height, self.depth);
        let mut flags = vec![0u8; w * h * d];
        let mut stack: Vec<IntVector3> = Vec::with_capacity(w * h * d);

        let flag = |flags: &mut Vec<u8>, x: usize, y: usize, z: usize| -> usize {
            let idx = x + w * (y + h * z);
            flags[idx] = 1;
            idx
        };

        for x in 0..w {
            for y in 0..h {
                let m = self.solid_bits_at_unchecked(x, y);
                for z in 0..d {
                    if (m >> z) & 1 != 0 {
                        flag(&mut flags, x, y, z);
                    }
                }
            }
        }

        for x in 0..w {
            for y in 0..h {
                if !self.is_solid(x as i32, y as i32, 0) {
                    stack.push(IntVector3::make(x as i32, y as i32, 0));
                    flag(&mut flags, x, y, 0);
                }
                if !self.is_solid(x as i32, y as i32, d as i32 - 1) {
                    stack.push(IntVector3::make(x as i32, y as i32, d as i32 - 1));
                    flag(&mut flags, x, y, d - 1);
                }
            }
        }
        for x in 0..w {
            for z in 1..d.saturating_sub(1) {
                if !self.is_solid(x as i32, 0, z as i32) {
                    stack.push(IntVector3::make(x as i32, 0, z as i32));
                    flag(&mut flags, x, 0, z);
                }
                if !self.is_solid(x as i32, h as i32 - 1, z as i32) {
                    stack.push(IntVector3::make(x as i32, h as i32 - 1, z as i32));
                    flag(&mut flags, x, h - 1, z);
                }
            }
        }
        for y in 1..h.saturating_sub(1) {
            for z in 1..d.saturating_sub(1) {
                if !self.is_solid(0, y as i32, z as i32) {
                    stack.push(IntVector3::make(0, y as i32, z as i32));
                    flag(&mut flags, 0, y, z);
                }
                if !self.is_solid(w as i32 - 1, y as i32, z as i32) {
                    stack.push(IntVector3::make(w as i32 - 1, y as i32, z as i32));
                    flag(&mut flags, w - 1, y, z);
                }
            }
        }

        while let Some(v) = stack.pop() {
            let x = v.x as usize;
            let y = v.y as usize;
            let z = v.z as usize;
            let visit =
                |stack: &mut Vec<IntVector3>, flags: &mut Vec<u8>, x: usize, y: usize, z: usize| {
                    flag(flags, x, y, z);
                    stack.push(IntVector3::make(x as i32, y as i32, z as i32));
                };
            if x > 0 && flags[(x - 1) + w * (y + h * z)] == 0 {
                visit(&mut stack, &mut flags, x - 1, y, z);
            }
            if x < w - 1 && flags[(x + 1) + w * (y + h * z)] == 0 {
                visit(&mut stack, &mut flags, x + 1, y, z);
            }
            if y > 0 && flags[x + w * ((y - 1) + h * z)] == 0 {
                visit(&mut stack, &mut flags, x, y - 1, z);
            }
            if y < h - 1 && flags[x + w * ((y + 1) + h * z)] == 0 {
                visit(&mut stack, &mut flags, x, y + 1, z);
            }
            if z > 0 && flags[x + w * (y + h * (z - 1))] == 0 {
                visit(&mut stack, &mut flags, x, y, z - 1);
            }
            if z < d - 1 && flags[x + w * (y + h * (z + 1))] == 0 {
                visit(&mut stack, &mut flags, x, y, z + 1);
            }
        }

        for z in 0..d {
            for y in 0..h {
                for x in 0..w {
                    if flags[x + w * (y + h * z)] == 0 {
                        // In debug builds the original asserts the voxel is air.
                        debug_assert!(!self.is_solid(x as i32, y as i32, z as i32));
                        let _ = self.set_solid(x as i32, y as i32, z as i32, 0xddbeef);
                    }
                }
            }
        }
    }

    /// Loads a KV6 model. Materials are set to `Default`.
    pub fn load_kv6<R: Read>(reader: &mut R) -> CoreResult<Self> {
        let mut magic = [0u8; 4];
        read_exact(reader, &mut magic, "Invalid magic")?;
        if &magic != b"Kvxl" {
            return Err(raise("Invalid magic"));
        }

        let mut header = [0u8; 24];
        read_exact(reader, &mut header, "File truncated: failed to read header")?;
        let xsiz = u32::from_le_bytes(header[0..4].try_into().unwrap());
        let ysiz = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let zsiz = u32::from_le_bytes(header[8..12].try_into().unwrap());
        let xpivot = f32::from_le_bytes(header[12..16].try_into().unwrap());
        let ypivot = f32::from_le_bytes(header[16..20].try_into().unwrap());
        let zpivot = f32::from_le_bytes(header[20..24].try_into().unwrap());
        let mut blklen_bytes = [0u8; 4];
        read_exact(
            reader,
            &mut blklen_bytes,
            "File truncated: failed to read header",
        )?;
        let blklen = u32::from_le_bytes(blklen_bytes);

        // The C++ struct is packed in the file: color u32, zPos u16,
        // visFaces u8, lighting u8 = 8 bytes per block.
        let mut blkdata = Vec::with_capacity(blklen as usize);
        for _ in 0..blklen {
            let mut b = [0u8; 8];
            read_exact(reader, &mut b, "File truncated: failed to read blocks")?;
            blkdata.push(Kv6Block {
                color: u32::from_le_bytes(b[0..4].try_into().unwrap()),
                z_pos: u16::from_le_bytes(b[4..6].try_into().unwrap()),
                vis_faces: b[6],
                lighting: b[7],
            });
        }

        let mut xoffset = Vec::with_capacity(xsiz as usize);
        for _ in 0..xsiz {
            let mut b = [0u8; 4];
            read_exact(reader, &mut b, "File truncated: failed to read xoffset")?;
            xoffset.push(u32::from_le_bytes(b));
        }

        let mut xyoffset = Vec::with_capacity((xsiz * ysiz) as usize);
        for _ in 0..(xsiz as usize * ysiz as usize) {
            let mut b = [0u8; 2];
            read_exact(reader, &mut b, "File truncated: failed to read xyoffset")?;
            xyoffset.push(u16::from_le_bytes(b));
        }

        for block in &blkdata {
            if block.z_pos as u32 >= zsiz {
                return Err(raise("File corrupted: blkData[i].zPos >= header.zsiz"));
            }
        }
        {
            let total: u64 = xyoffset.iter().map(|&v| v as u64).sum();
            if total != blkdata.len() as u64 {
                return Err(raise("File corrupted: sum(xyoffset) != blkdata.size()"));
            }
        }

        let mut model = VoxelModel::new(xsiz as usize, ysiz as usize, zsiz as usize)?;
        model.set_origin(Vector3::make(-xpivot, -ypivot, -zpivot));

        let mut pos = 0usize;
        for x in 0..xsiz as usize {
            for y in 0..ysiz as usize {
                let mut span_blocks = xyoffset[x * ysiz as usize + y] as i32;
                let mut last_z = -1i32;
                while span_blocks > 0 {
                    span_blocks -= 1;
                    let block = &blkdata[pos];
                    if model.is_solid(x as i32, y as i32, block.z_pos as i32) {
                        return Err(raise(format!(
                            "Duplicate voxel ({x}, {y}, {})",
                            block.z_pos
                        )));
                    }
                    if block.z_pos as i32 <= last_z {
                        return Err(raise("Not Z-sorted"));
                    }
                    last_z = block.z_pos as i32;
                    model.set_solid(
                        x as i32,
                        y as i32,
                        block.z_pos as i32,
                        swap_color(block.color),
                    )?;
                    pos += 1;
                }
            }
        }
        debug_assert_eq!(pos, blkdata.len());
        model.hollow_fill();
        Ok(model)
    }
}

#[derive(Debug, Clone, Copy)]
struct Kv6Block {
    color: u32,
    z_pos: u16,
    #[allow(dead_code)]
    vis_faces: u8,
    #[allow(dead_code)]
    lighting: u8,
}

fn swap_color(col: u32) -> u32 {
    let bytes = col.to_le_bytes();
    // Swap bytes 0 and 2, then keep the lower 24 bits.
    let swapped = u32::from_le_bytes([bytes[2], bytes[1], bytes[0], bytes[3]]);
    swapped & 0x00ff_ffff
}

fn read_exact<R: Read>(reader: &mut R, buf: &mut [u8], message: &str) -> CoreResult<()> {
    reader
        .read_exact(buf)
        .map_err(|_| raise(message.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_validated() {
        assert!(VoxelModel::new(0, 1, 1).is_err());
        assert!(VoxelModel::new(4097, 1, 1).is_err());
        assert!(VoxelModel::new(1, 1, 65).is_err());
        let m = VoxelModel::new(1, 1, 1).unwrap();
        assert_eq!(m.width(), 1);
    }

    #[test]
    fn solid_and_color() {
        let mut m = VoxelModel::new(4, 3, 8).unwrap();
        assert!(!m.is_solid(1, 1, 1));
        m.set_solid(1, 1, 3, 0x123456).unwrap();
        assert!(m.is_solid(1, 1, 3));
        assert_eq!(m.color(1, 1, 3).unwrap(), 0x123456);
        m.set_air(1, 1, 3).unwrap();
        assert!(!m.is_solid(1, 1, 3));
        assert!(!m.is_solid(-1, 0, 0));
        assert!(m.color(-1, 0, 0).is_err());
    }

    #[test]
    fn hollow_fill_seals_cavity() {
        // 5x5x5 shell, one empty voxel in the middle.
        let mut m = VoxelModel::new(5, 5, 5).unwrap();
        for x in 0..5 {
            for y in 0..5 {
                for z in 0..5 {
                    let on_shell = x == 0 || y == 0 || z == 0 || x == 4 || y == 4 || z == 4;
                    if on_shell {
                        m.set_solid(x, y, z, 0xffffff).unwrap();
                    }
                }
            }
        }
        assert!(!m.is_solid(2, 2, 2));
        m.hollow_fill();
        assert!(m.is_solid(2, 2, 2));
        assert_eq!(m.color(2, 2, 2).unwrap(), 0xddbeef);
    }

    #[test]
    fn material_replaced() {
        let mut m = VoxelModel::new(2, 2, 2).unwrap();
        m.set_solid(0, 0, 0, 0x0000ff).unwrap();
        m.force_material(MaterialType::Emissive);
        assert_eq!(m.color(0, 0, 0).unwrap(), 0x010000ff);
    }

    fn build_kv6() -> Vec<u8> {
        // 2x1x2 model: (0,0,0) red, (1,0,1) blue.
        let mut data = Vec::new();
        data.extend_from_slice(b"Kvxl");
        data.extend_from_slice(&2u32.to_le_bytes()); // xsiz
        data.extend_from_slice(&1u32.to_le_bytes()); // ysiz
        data.extend_from_slice(&2u32.to_le_bytes()); // zsiz
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes()); // blklen
                                                     // Block 1: color 0x0000ff (stored as BGR-ish; swap makes it red).
        data.extend_from_slice(&0x0000ffu32.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.push(0);
        data.push(0);
        // Block 2: color 0xff0000 -> blue.
        data.extend_from_slice(&0xff0000u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.push(0);
        data.push(0);
        // xoffset (unused by the loader).
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        // xyoffset for (0,0)=1 and (1,0)=1.
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data
    }

    #[test]
    fn kv6_loads() {
        let data = build_kv6();
        let m = VoxelModel::load_kv6(&mut &data[..]).unwrap();
        assert!(m.is_solid(0, 0, 0));
        assert!(m.is_solid(1, 0, 1));
        // `swap_color` swaps the red and blue bytes and drops the alpha byte.
        assert_eq!(m.color(0, 0, 0).unwrap(), 0xff0000);
        assert_eq!(m.color(1, 0, 1).unwrap(), 0x0000ff);
    }
}
