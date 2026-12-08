//! Port of `Sources/Client/GameMap.h` / `GameMap.cpp`.
//!
//! The map is a fixed 512×512×64 voxel grid. Solid bits are one `u64` per
//! column; colors are one `u32` per voxel in `0xHHBBGGRR` order (the top byte
//! is health). Save/Load use the VOXLAP5 run-length format, byte-for-byte
//! compatible with Ace of Spades servers.

use std::sync::{Arc, Mutex};

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3, sample_random};
use osp_core::stream::Stream;

pub const DEFAULT_WIDTH: usize = 512;
pub const DEFAULT_HEIGHT: usize = 512;
pub const DEFAULT_DEPTH: usize = 64;

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

pub trait GameMapListener: Send + Sync {
    fn game_map_changed(&self, x: i32, y: i32, z: i32, map: &GameMap);
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RayCastResult {
    pub hit: bool,
    pub start_solid: bool,
    pub hit_pos: Vector3,
    pub hit_block: IntVector3,
    pub normal: IntVector3,
}

pub struct GameMap {
    solid_map: Vec<u64>,
    color_map: Vec<u32>,
    listeners: Mutex<Vec<Arc<dyn GameMapListener>>>,
}

impl GameMap {
    /// Creates a map with only the ground layer (`z = 0`) solid.
    pub fn new() -> Self {
        let mut solid_map = vec![0u64; DEFAULT_WIDTH * DEFAULT_HEIGHT];
        let mut color_map = vec![0u32; DEFAULT_WIDTH * DEFAULT_HEIGHT * DEFAULT_DEPTH];
        for y in 0..DEFAULT_HEIGHT {
            for x in 0..DEFAULT_WIDTH {
                solid_map[x + y * DEFAULT_WIDTH] = 1;
                for z in 0..DEFAULT_DEPTH {
                    let mut col = 0x0028_4067u32;
                    col ^= (sample_random() as u32) & 0x0007_0707;
                    // Health = 100 in the top byte.
                    color_map[(x + y * DEFAULT_WIDTH) * DEFAULT_DEPTH + z] =
                        col.wrapping_add(100u32 * 0x0100_0000);
                }
            }
        }
        Self {
            solid_map,
            color_map,
            listeners: Mutex::new(Vec::new()),
        }
    }

    /// Generates a deterministic, entirely code-defined world.
    ///
    /// The project bundles no assets, so this is the default map: layered
    /// sine waves produce rolling hills, with sand at low altitude, grass in
    /// the middle and bare rock on the peaks. Colors use the same
    /// `0xHHBBGGRR` layout as server maps.
    pub fn procedural() -> Self {
        let mut solid_map = vec![0u64; DEFAULT_WIDTH * DEFAULT_HEIGHT];
        let mut color_map = vec![0u32; DEFAULT_WIDTH * DEFAULT_HEIGHT * DEFAULT_DEPTH];

        for y in 0..DEFAULT_HEIGHT {
            for x in 0..DEFAULT_WIDTH {
                let fx = x as f32;
                let fy = y as f32;
                let height = (10.0
                    + 4.0 * (fx * 0.031).sin()
                    + 3.0 * (fy * 0.043).cos()
                    + 2.0 * ((fx + fy) * 0.017).sin()
                    + 1.5 * ((fx - fy) * 0.023).cos())
                .clamp(2.0, 40.0) as i32;
                let height = height.clamp(0, DEFAULT_DEPTH as i32 - 1);

                solid_map[x + y * DEFAULT_WIDTH] = (1u64 << (height as u32 + 1)) - 1;

                for z in 0..=height {
                    let (r, g, b) = if z == height {
                        if height > 22 {
                            (0x8a, 0x7a, 0x6a) // rock
                        } else if height > 12 {
                            (0x5f, 0x8a, 0x46) // grass
                        } else {
                            (0xc2, 0xb2, 0x7a) // sand
                        }
                    } else {
                        (0x6b, 0x4f, 0x32) // dirt
                    };
                    color_map[(x + y * DEFAULT_WIDTH) * DEFAULT_DEPTH + z as usize] =
                        0x6400_0000 | ((b as u32) << 16) | ((g as u32) << 8) | r as u32;
                }
            }
        }

        Self {
            solid_map,
            color_map,
            listeners: Mutex::new(Vec::new()),
        }
    }

    /// Bounds of the compact test map: a 128x128 playable island centered in
    /// the 512x512 VOXLAP world, surrounded by a solid wall and open sky.
    pub const SMALL_MIN: i32 = 192;
    pub const SMALL_MAX: i32 = 320;

    /// A compact procedural island for testing: the same 512x512 storage as
    /// the protocol requires, but only a 128x128 arena is playable. Everything
    /// outside is empty and a wall at the boundary keeps players inside.
    pub fn procedural_small() -> Self {
        let mut solid_map = vec![0u64; DEFAULT_WIDTH * DEFAULT_HEIGHT];
        let mut color_map = vec![0u32; DEFAULT_WIDTH * DEFAULT_HEIGHT * DEFAULT_DEPTH];
        let min = Self::SMALL_MIN;
        let max = Self::SMALL_MAX;

        for y in min..max {
            for x in min..max {
                let fx = x as f32;
                let fy = y as f32;
                let height = (8.0
                    + 3.0 * (fx * 0.10).sin()
                    + 2.0 * (fy * 0.13).cos()
                    + 1.5 * ((fx + fy) * 0.07).sin())
                .clamp(2.0, 18.0) as i32;
                let height = height.clamp(0, DEFAULT_DEPTH as i32 - 1);
                let index = x as usize + y as usize * DEFAULT_WIDTH;
                solid_map[index] = (1u64 << (height as u32 + 1)) - 1;
                for z in 0..=height {
                    let (r, g, b) = if z == height {
                        if height > 14 {
                            (0x8a, 0x7a, 0x6a)
                        } else if height > 8 {
                            (0x5f, 0x8a, 0x46)
                        } else {
                            (0xc2, 0xb2, 0x7a)
                        }
                    } else {
                        (0x6b, 0x4f, 0x32)
                    };
                    color_map[(x as usize + y as usize * DEFAULT_WIDTH) * DEFAULT_DEPTH
                        + z as usize] = 0x6400_0000 | ((b as u32) << 16) | ((g as u32) << 8) | r as u32;
                }
            }
        }

        // A wall on the arena edge, two blocks thick, so nobody walks off the
        // island while testing.
        for y in min..max {
            for x in [min, min + 1, max - 2, max - 1] {
                Self::raise_wall(&mut solid_map, &mut color_map, x, y);
            }
        }
        for x in min..max {
            for y in [min, min + 1, max - 2, max - 1] {
                Self::raise_wall(&mut solid_map, &mut color_map, x, y);
            }
        }

        Self {
            solid_map,
            color_map,
            listeners: Mutex::new(Vec::new()),
        }
    }

    fn raise_wall(solid_map: &mut [u64], color_map: &mut [u32], x: i32, y: i32) {
        let index = x as usize + y as usize * DEFAULT_WIDTH;
        let height = 14i32;
        solid_map[index] |= (1u64 << (height as u32 + 1)) - 1;
        for z in 0..=height {
            color_map[(x as usize + y as usize * DEFAULT_WIDTH) * DEFAULT_DEPTH + z as usize] =
                0x64_8a7a6a;
        }
    }

    pub fn width(&self) -> usize {
        DEFAULT_WIDTH
    }
    pub fn height(&self) -> usize {
        DEFAULT_HEIGHT
    }
    pub fn depth(&self) -> usize {
        DEFAULT_DEPTH
    }

    #[inline]
    fn solid_index(x: i32, y: i32) -> usize {
        x as usize + y as usize * DEFAULT_WIDTH
    }

    #[inline]
    fn color_index(x: i32, y: i32, z: i32) -> usize {
        (x as usize + y as usize * DEFAULT_WIDTH) * DEFAULT_DEPTH + z as usize
    }

    pub fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        debug_assert!((0..DEFAULT_WIDTH as i32).contains(&x));
        debug_assert!((0..DEFAULT_HEIGHT as i32).contains(&y));
        debug_assert!((0..DEFAULT_DEPTH as i32).contains(&z));
        (self.solid_map[Self::solid_index(x, y)] >> (z as u32)) & 1 != 0
    }

    /// Returns `0xHHBBGGRR` where `HH` is health (up to 100).
    pub fn get_color(&self, x: i32, y: i32, z: i32) -> u32 {
        debug_assert!((0..DEFAULT_WIDTH as i32).contains(&x));
        debug_assert!((0..DEFAULT_HEIGHT as i32).contains(&y));
        debug_assert!((0..DEFAULT_DEPTH as i32).contains(&z));
        self.color_map[Self::color_index(x, y, z)]
    }

    #[inline]
    pub fn get_solid_map_wrapped(&self, x: i32, y: i32) -> u64 {
        self.solid_map[(x as usize & (DEFAULT_WIDTH - 1))
            + (y as usize & (DEFAULT_HEIGHT - 1)) * DEFAULT_WIDTH]
    }

    #[inline]
    pub fn is_solid_wrapped(&self, x: i32, y: i32, z: i32) -> bool {
        if z < 0 {
            return false;
        }
        if z as usize >= DEFAULT_DEPTH {
            return true;
        }
        (self.get_solid_map_wrapped(x, y) >> (z as u32)) & 1 != 0
    }

    #[inline]
    pub fn get_color_wrapped(&self, x: i32, y: i32, z: i32) -> u32 {
        self.color_map[((x as usize & (DEFAULT_WIDTH - 1))
            + (y as usize & (DEFAULT_HEIGHT - 1)) * DEFAULT_WIDTH)
            * DEFAULT_DEPTH
            + (z as usize & (DEFAULT_DEPTH - 1))]
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, solid: bool, color: u32, unsafe_: bool) {
        debug_assert!((0..DEFAULT_WIDTH as i32).contains(&x));
        debug_assert!((0..DEFAULT_HEIGHT as i32).contains(&y));
        debug_assert!((0..DEFAULT_DEPTH as i32).contains(&z));

        let sidx = Self::solid_index(x, y);
        let cidx = Self::color_index(x, y, z);
        let mask = 1u64 << z;
        let value = self.solid_map[sidx];
        let mut changed = false;
        if (value & mask) != if solid { mask } else { 0 } {
            changed = true;
            let mut new_value = value & !mask;
            if solid {
                new_value |= mask;
            }
            self.solid_map[sidx] = new_value;
        }
        if solid && color != self.color_map[cidx] {
            changed = true;
            self.color_map[cidx] = color;
        }

        if !unsafe_ && changed {
            let listeners = self.listeners.lock().unwrap();
            for listener in listeners.iter() {
                listener.game_map_changed(x, y, z, self);
            }
        }
    }

    pub fn add_listener(&self, listener: Arc<dyn GameMapListener>) {
        self.listeners.lock().unwrap().push(listener);
    }

    pub fn remove_listener(&self, listener: &Arc<dyn GameMapListener>) {
        let mut listeners = self.listeners.lock().unwrap();
        listeners.retain(|l| !Arc::ptr_eq(l, listener));
    }

    fn is_surface(&self, x: i32, y: i32, z: i32) -> bool {
        if !self.is_solid(x, y, z) {
            return false;
        }
        if z == 0 {
            return true;
        }
        if x > 0 && !self.is_solid(x - 1, y, z) {
            return true;
        }
        if x < DEFAULT_WIDTH as i32 - 1 && !self.is_solid(x + 1, y, z) {
            return true;
        }
        if y > 0 && !self.is_solid(x, y - 1, z) {
            return true;
        }
        if y < DEFAULT_HEIGHT as i32 - 1 && !self.is_solid(x, y + 1, z) {
            return true;
        }
        if !self.is_solid(x, y, z - 1) {
            return true;
        }
        if z < DEFAULT_DEPTH as i32 - 1 && !self.is_solid(x, y, z + 1) {
            return true;
        }
        false
    }

    pub fn clip_box(&self, x: i32, y: i32, z: i32) -> bool {
        if x < 0 || x >= 512 || y < 0 || y >= 512 {
            return true;
        }
        if z < 0 {
            return false;
        }
        let mut sz = z;
        if sz == 63 {
            sz = 62;
        } else if sz >= 64 {
            return true;
        }
        self.is_solid(x, y, sz)
    }

    pub fn clip_world(&self, x: i32, y: i32, z: i32) -> bool {
        if x < 0 || x >= 512 || y < 0 || y >= 512 {
            return false;
        }
        if z < 0 {
            return false;
        }
        let mut sz = z;
        if sz == 63 {
            sz = 62;
        } else if sz >= 63 {
            return true;
        }
        self.is_solid(x, y, sz)
    }

    pub fn clip_box_f(&self, x: f32, y: f32, z: f32) -> bool {
        self.clip_box(x.floor() as i32, y.floor() as i32, z.floor() as i32)
    }

    pub fn clip_world_f(&self, x: f32, y: f32, z: f32) -> bool {
        self.clip_world(x.floor() as i32, y.floor() as i32, z.floor() as i32)
    }

    /// Vanilla-compatible ray cast. Returns the first solid block hit.
    pub fn cast_ray(&self, v0: Vector3, v1: Vector3, length: f32) -> Option<IntVector3> {
        let v1 = v0 + v1 * length;

        let mut f = Vector3::zero();
        let mut g = Vector3::zero();
        let mut d = IntVector3::default();
        let a = v0.floor();
        let c = v1.floor();
        let mut cnt: i64 = 0;

        if c.x < a.x {
            d.x = -1;
            f.x = v0.x - a.x as f32;
            g.x = (v0.x - v1.x) * 1024.0;
            cnt += (a.x - c.x) as i64;
        } else if c.x != a.x {
            d.x = 1;
            f.x = a.x as f32 + 1.0 - v0.x;
            g.x = (v1.x - v0.x) * 1024.0;
            cnt += (c.x - a.x) as i64;
        }
        if c.y < a.y {
            d.y = -1;
            f.y = v0.y - a.y as f32;
            g.y = (v0.y - v1.y) * 1024.0;
            cnt += (a.y - c.y) as i64;
        } else if c.y != a.y {
            d.y = 1;
            f.y = a.y as f32 + 1.0 - v0.y;
            g.y = (v1.y - v0.y) * 1024.0;
            cnt += (c.y - a.y) as i64;
        }
        if c.z < a.z {
            d.z = -1;
            f.z = v0.z - a.z as f32;
            g.z = (v0.z - v1.z) * 1024.0;
            cnt += (a.z - c.z) as i64;
        } else if c.z != a.z {
            d.z = 1;
            f.z = a.z as f32 + 1.0 - v0.z;
            g.z = (v1.z - v0.z) * 1024.0;
            cnt += (c.z - a.z) as i64;
        }

        let pp = Vector3::make(
            f.x * g.z - f.z * g.x,
            f.y * g.z - f.z * g.y,
            f.y * g.x - f.x * g.y,
        );
        let mut p = pp.floor();
        let i = g.floor();

        if cnt > length as i64 {
            cnt = length as i64;
        }

        let mut a = a;
        let mut last_solid_map = self.get_solid_map_wrapped(a.x, a.y);
        if a.z < 0 && d.z < 0 {
            return None;
        } else if a.z < 0 {
            while cnt > 0 && a.z < 0 {
                if ((p.x | p.y) >= 0) && (a.z != c.z) {
                    a.z += d.z;
                    p.x -= i.x;
                    p.y -= i.y;
                } else if (p.z >= 0) && (a.x != c.x) {
                    a.x += d.x;
                    p.x += i.z;
                    p.z -= i.y;
                } else {
                    a.y += d.y;
                    p.y += i.z;
                    p.z += i.x;
                }
                cnt -= 1;
            }
        } else if a.z >= 64 {
            return Some(a);
        }

        while cnt > 0 {
            if ((p.x | p.y) >= 0) && (a.z != c.z) {
                a.z += d.z;
                p.x -= i.x;
                p.y -= i.y;
                if a.z < 0 && d.z < 0 {
                    return None;
                } else if a.z >= 64 {
                    return Some(a);
                }
            } else if (p.z >= 0) && (a.x != c.x) {
                a.x += d.x;
                p.x += i.z;
                p.z -= i.y;
                last_solid_map = self.get_solid_map_wrapped(a.x, a.y);
            } else {
                a.y += d.y;
                p.y += i.z;
                p.z += i.x;
                last_solid_map = self.get_solid_map_wrapped(a.x, a.y);
            }

            if (last_solid_map >> (a.z as u32)) & 1 != 0 {
                return Some(a);
            }
            cnt -= 1;
        }
        None
    }

    /// Accurate (and slower) ray cast.
    pub fn cast_ray2(&self, v0: Vector3, dir: Vector3, max_steps: i32) -> RayCastResult {
        let dir = dir.normalize();
        let mut iv = v0.floor();

        if self.is_solid_wrapped(iv.x, iv.y, iv.z) {
            return RayCastResult {
                hit: true,
                start_solid: true,
                hit_pos: v0,
                hit_block: iv,
                normal: IntVector3::make(0, 0, 0),
            };
        }

        let mut fv = Vector3::zero();
        fv.x = if dir.x > 0.0 {
            (iv.x + 1) as f32 - v0.x
        } else {
            v0.x - iv.x as f32
        };
        fv.y = if dir.y > 0.0 {
            (iv.y + 1) as f32 - v0.y
        } else {
            v0.y - iv.y as f32
        };
        fv.z = if dir.z > 0.0 {
            (iv.z + 1) as f32 - v0.z
        } else {
            v0.z - iv.z as f32
        };

        let mut inv_x = dir.x;
        let mut inv_y = dir.y;
        let mut inv_z = dir.z;
        if inv_x != 0.0 {
            inv_x = 1.0 / inv_x.abs();
        }
        if inv_y != 0.0 {
            inv_y = 1.0 / inv_y.abs();
        }
        if inv_z != 0.0 {
            inv_z = 1.0 / inv_z.abs();
        }

        for _ in 0..max_steps {
            let mut next_block = IntVector3::default();
            let mut has_next_block = 0;
            let mut next_block_time = 0.0f32;

            if inv_x != 0.0 {
                next_block = iv;
                if dir.x > 0.0 {
                    next_block.x += 1;
                } else {
                    next_block.x -= 1;
                }
                next_block_time = fv.x * inv_x;
                has_next_block = 1;
            }
            if inv_y != 0.0 {
                let t = fv.y * inv_y;
                if has_next_block == 0 || t < next_block_time {
                    next_block = iv;
                    if dir.y > 0.0 {
                        next_block.y += 1;
                    } else {
                        next_block.y -= 1;
                    }
                    next_block_time = t;
                    has_next_block = 2;
                }
            }
            if inv_z != 0.0 {
                let t = fv.z * inv_z;
                if has_next_block == 0 || t < next_block_time {
                    next_block = iv;
                    if dir.z > 0.0 {
                        next_block.z += 1;
                    } else {
                        next_block.z -= 1;
                    }
                    next_block_time = t;
                    has_next_block = 3;
                }
            }
            debug_assert!(has_next_block != 0);

            if has_next_block == 1 {
                fv.x = 1.0;
            } else {
                fv.x -= dir.x.abs() * next_block_time;
            }
            if has_next_block == 2 {
                fv.y = 1.0;
            } else {
                fv.y -= dir.y.abs() * next_block_time;
            }
            if has_next_block == 3 {
                fv.z = 1.0;
            } else {
                fv.z -= dir.z.abs() * next_block_time;
            }

            let normal = iv - next_block;
            if self.is_solid_wrapped(next_block.x, next_block.y, next_block.z) {
                let mut hit_pos = Vector3::zero();
                hit_pos.x = if dir.x > 0.0 {
                    (next_block.x + 1) as f32 - fv.x
                } else {
                    next_block.x as f32 + fv.x
                };
                hit_pos.y = if dir.y > 0.0 {
                    (next_block.y + 1) as f32 - fv.y
                } else {
                    next_block.y as f32 + fv.y
                };
                hit_pos.z = if dir.z > 0.0 {
                    (next_block.z + 1) as f32 - fv.z
                } else {
                    next_block.z as f32 + fv.z
                };
                return RayCastResult {
                    hit: true,
                    start_solid: false,
                    hit_pos,
                    hit_block: next_block,
                    normal,
                };
            }
            iv = next_block;
        }

        RayCastResult {
            hit: false,
            start_solid: false,
            hit_pos: v0,
            hit_block: IntVector3::default(),
            normal: IntVector3::default(),
        }
    }

    /// Saves the map in the VOXLAP5 run-length format.
    pub fn save<W: std::io::Write>(&self, writer: &mut W) -> CoreResult<()> {
        let w = DEFAULT_WIDTH as i32;
        let h = DEFAULT_HEIGHT as i32;
        let d = DEFAULT_DEPTH as i32;
        let mut buffer = Vec::with_capacity(10 * 1024 * 1024);
        // VOXLAP stores z with 0 at the sky; the game world is z-up. Serialize
        // through a flipped view so the client and piqueserver see the same map.
        let zf = |z: i32| d - 1 - z;
        let solid = |x: i32, y: i32, z: i32| self.is_solid(x, y, zf(z));
        let surface = |x: i32, y: i32, z: i32| self.is_surface(x, y, zf(z));
        let color = |x: i32, y: i32, z: i32| self.get_color(x, y, zf(z));

        for y in 0..h {
            for x in 0..w {
                let mut k = 0i32;
                while k < d {
                    let air_start = k;
                    while k < d && !solid(x, y, k) {
                        k += 1;
                    }
                    let top_colors_start = k;
                    while k < d && surface(x, y, k) {
                        k += 1;
                    }
                    let top_colors_end = k;
                    while k < d && solid(x, y, k) && !surface(x, y, k) {
                        k += 1;
                    }
                    let bottom_colors_start = k;

                    let mut z = k;
                    while z < d && surface(x, y, z) {
                        z += 1;
                    }
                    if z != d {
                        while surface(x, y, k) {
                            k += 1;
                        }
                    }
                    let bottom_colors_end = k;

                    let top_colors_len = top_colors_end - top_colors_start;
                    let bottom_colors_len = bottom_colors_end - bottom_colors_start;
                    let colors = top_colors_len + bottom_colors_len;

                    if k == d {
                        buffer.push(0);
                    } else {
                        buffer.push((colors + 1) as u8);
                    }
                    buffer.push(top_colors_start as u8);
                    buffer.push((top_colors_end - 1) as u8);
                    buffer.push(air_start as u8);

                    for z in 0..top_colors_len {
                        write_color(&mut buffer, color(x, y, top_colors_start + z));
                    }
                    for z in 0..bottom_colors_len {
                        write_color(&mut buffer, color(x, y, bottom_colors_start + z));
                    }
                }
            }
        }

        writer.write(&buffer).map_err(CoreError::from)?;
        Ok(())
    }

    /// Loads a map from a stream (raw, decompressed VOXLAP5 data).
    pub fn load(
        stream: &mut dyn Stream,
        on_progress: Option<&mut dyn FnMut(usize)>,
    ) -> CoreResult<Self> {
        let data = stream.read_all()?;
        Self::load_from_bytes(&data, on_progress)
    }

    /// Loads a map from raw VOXLAP5 bytes.
    pub fn load_from_bytes(
        data: &[u8],
        mut on_progress: Option<&mut dyn FnMut(usize)>,
    ) -> CoreResult<Self> {
        let mut map = GameMap::new();
        let mut pos = 0usize;
        let d = DEFAULT_DEPTH as i32;
        let zf = |z: i32| d - 1 - z;

        if let Some(cb) = on_progress.as_mut() {
            cb(0);
        }

        for y in 0..DEFAULT_HEIGHT as i32 {
            for x in 0..DEFAULT_WIDTH as i32 {
                let sidx = Self::solid_index(x, y);
                map.solid_map[sidx] = u64::MAX;

                let mut z = 0i32;
                loop {
                    let number = read_i8(data, pos)?;
                    let top_start = read_i8(data, pos + 1)?;
                    let top_end = read_i8(data, pos + 2)?;

                    for i in z..top_start {
                        map.set(x, y, zf(i), false, 0, true);
                    }

                    let mut color_offset = pos + 4;
                    z = top_start;
                    while z <= top_end {
                        let col = swap_color(read_u32(data, color_offset)?);
                        map.set(x, y, zf(z), true, col, true);
                        color_offset += 4;
                        z += 1;
                    }

                    if top_end == 62 {
                        let col = map.get_color(x, y, zf(62));
                        map.set(x, y, zf(63), true, col, true);
                    }

                    let len_bottom = top_end - top_start + 1;

                    if number == 0 {
                        pos += 4 * (len_bottom as usize + 1);
                        break;
                    }

                    let len_top = (number - 1) - len_bottom;
                    pos += (number as usize) * 4;

                    let bottom_end = read_i8(data, pos + 3)?;
                    let bottom_start = bottom_end - len_top;
                    for z in bottom_start..bottom_end {
                        let col = swap_color(read_u32(data, color_offset)?);
                        map.set(x, y, zf(z), true, col, true);
                        color_offset += 4;
                    }
                    if bottom_end == 63 {
                        let col = map.get_color(x, y, zf(62));
                        map.set(x, y, zf(63), true, col, true);
                    }
                }

                if let Some(cb) = on_progress.as_mut() {
                    cb(x as usize + y as usize * DEFAULT_WIDTH + 1);
                }
            }
        }

        Ok(map)
    }
}

impl Default for GameMap {
    fn default() -> Self {
        Self::new()
    }
}

fn write_color(buffer: &mut Vec<u8>, color: u32) {
    buffer.push((color >> 16) as u8);
    buffer.push((color >> 8) as u8);
    buffer.push(color as u8);
    buffer.push((color >> 24) as u8);
}

fn swap_color(col: u32) -> u32 {
    let b = col.to_le_bytes();
    let swapped = u32::from_le_bytes([b[2], b[1], b[0], b[3]]);
    (swapped & 0x00ff_ffff) | (100u32 * 0x0100_0000)
}

fn read_i8(data: &[u8], pos: usize) -> CoreResult<i32> {
    data.get(pos)
        .map(|&b| b as i8 as i32)
        .ok_or_else(|| raise("Unexpected EOF"))
}

fn read_u32(data: &[u8], pos: usize) -> CoreResult<u32> {
    let bytes = data
        .get(pos..pos + 4)
        .ok_or_else(|| raise("Unexpected EOF"))?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingListener(AtomicUsize);
    impl GameMapListener for CountingListener {
        fn game_map_changed(&self, _x: i32, _y: i32, _z: i32, _map: &GameMap) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn small_map_is_a_bounded_island() {
        let map = GameMap::procedural_small();
        // The arena has ground at the center.
        assert!(map.is_solid(256, 256, 0));
        // Outside the 192..320 arena is empty sky.
        assert!(!map.is_solid(10, 10, 0));
        assert!(!map.is_solid(400, 400, 0));
        // The boundary wall keeps players inside.
        assert!(map.is_solid(GameMap::SMALL_MIN, 256, 5));
        assert!(map.is_solid(GameMap::SMALL_MAX - 1, 256, 5));
        // Terrain heights vary inside the arena.
        let mut heights = std::collections::HashSet::new();
        for x in (GameMap::SMALL_MIN + 8..GameMap::SMALL_MAX - 8).step_by(8) {
            for y in (GameMap::SMALL_MIN + 8..GameMap::SMALL_MAX - 8).step_by(8) {
                let mut h = 0;
                for z in 0..DEFAULT_DEPTH as i32 {
                    if map.is_solid(x, y, z) {
                        h = z;
                    }
                }
                heights.insert(h);
            }
        }
        assert!(heights.len() > 1, "small map must not be flat");
    }

    #[test]
    fn procedural_map_varies_and_is_healthy() {
        let map = GameMap::procedural();
        assert!(map.is_solid(0, 0, 0));
        let mut heights = std::collections::HashSet::new();
        for x in 0..64 {
            for y in 0..64 {
                let mut h = 0;
                for z in 0..DEFAULT_DEPTH as i32 {
                    if map.is_solid(x * 4, y * 4, z) {
                        h = z;
                    }
                }
                heights.insert(h);
                assert_eq!(map.get_color(x * 4, y * 4, h) >> 24, 100);
            }
        }
        assert!(heights.len() > 1, "terrain must not be flat");
    }

    #[test]
    fn default_map_has_ground_only() {
        let map = GameMap::new();
        assert!(map.is_solid(0, 0, 0));
        assert!(map.is_solid(511, 511, 0));
        assert!(!map.is_solid(0, 0, 1));
        assert_eq!(map.get_color(10, 10, 0) >> 24, 100);
    }

    #[test]
    fn set_notifies_listener() {
        let mut map = GameMap::new();
        let counter = Arc::new(CountingListener(AtomicUsize::new(0)));
        let listener: Arc<dyn GameMapListener> = counter.clone();
        map.add_listener(listener.clone());
        map.set(1, 2, 3, true, 0x00112233, false);
        assert!(map.is_solid(1, 2, 3));
        assert_eq!(map.get_color(1, 2, 3), 0x00112233);
        assert_eq!(counter.0.load(Ordering::SeqCst), 1);
        map.set(1, 2, 3, true, 0x00112233, false);
        assert_eq!(counter.0.load(Ordering::SeqCst), 1);
        map.remove_listener(&listener);
    }

    #[test]
    fn wrapped_access() {
        let map = GameMap::new();
        assert_eq!(
            map.get_solid_map_wrapped(-1, -1),
            map.get_solid_map_wrapped(511, 511)
        );
        assert!(!map.is_solid_wrapped(0, 0, -1));
        assert!(map.is_solid_wrapped(0, 0, 64));
        assert!(map.is_solid_wrapped(-1, -1, 0));
    }

    #[test]
    fn clipping_rules() {
        let map = GameMap::new();
        assert!(map.clip_box(-1, 0, 0));
        assert!(!map.clip_world(-1, 0, 0));
        assert!(!map.clip_box(0, 0, -1));
        assert!(map.clip_box(0, 0, 64));
        assert!(map.clip_box(0, 0, 0));
        assert!(!map.clip_box(0, 0, 5));
        // z=63 is treated as z=62 (air here).
        assert!(!map.clip_box(0, 0, 63));
        assert!(!map.clip_world(0, 0, 63));
    }

    #[test]
    fn raycast_down_hits_ground() {
        let map = GameMap::new();
        let result = map.cast_ray2(
            Vector3::make(10.5, 10.5, 20.0),
            Vector3::make(0.0, 0.0, -1.0),
            100,
        );
        assert!(result.hit);
        assert!(!result.start_solid);
        assert_eq!(result.hit_block, IntVector3::make(10, 10, 0));
        assert_eq!(result.normal, IntVector3::make(0, 0, 1));
    }

    #[test]
    fn raycast_up_hits_the_implicit_ceiling() {
        let map = GameMap::new();
        // `is_solid_wrapped` treats z >= depth as solid, exactly like the
        // original; an upward ray therefore hits the implicit ceiling.
        let result = map.cast_ray2(
            Vector3::make(10.5, 10.5, 20.0),
            Vector3::make(0.0, 0.0, 1.0),
            100,
        );
        assert!(result.hit);
        assert_eq!(result.hit_block, IntVector3::make(10, 10, 64));
    }

    #[test]
    fn save_load_roundtrip() {
        let mut map = GameMap::new();
        // Build a small structure and a hole.
        for z in 0..4 {
            map.set(100, 100, z, true, 0x64_00ff00, true);
        }
        map.set(100, 100, 0, false, 0, true);
        map.set(101, 100, 2, true, 0x64_ff0000, true);

        let mut saved = Vec::new();
        map.save(&mut saved).unwrap();
        assert!(!saved.is_empty());

        let loaded = GameMap::load_from_bytes(&saved, None).unwrap();
        assert!(!loaded.is_solid(100, 100, 0));
        assert!(loaded.is_solid(100, 100, 1));
        assert!(loaded.is_solid(100, 100, 2));
        assert!(loaded.is_solid(100, 100, 3));
        assert!(loaded.is_solid(101, 100, 2));

        // Solid columns must agree everywhere.
        for y in 0..DEFAULT_HEIGHT as i32 {
            for x in 0..DEFAULT_WIDTH as i32 {
                assert_eq!(
                    map.get_solid_map_wrapped(x, y),
                    loaded.get_solid_map_wrapped(x, y),
                    "column ({x}, {y})"
                );
            }
        }
        // Color roundtrip (Save writes B,G,R,H; Load converts back).
        assert_eq!(loaded.get_color(100, 100, 1), 0x64_00ff00);
        assert_eq!(loaded.get_color(101, 100, 2), 0x64_ff0000);
    }

    #[test]
    fn vanilla_cast_ray_returns_hit() {
        let map = GameMap::new();
        // Start above the ground and look straight down.
        let hit = map.cast_ray(
            Vector3::make(5.5, 5.5, 10.0),
            Vector3::make(0.0, 0.0, -1.0),
            20.0,
        );
        assert!(hit.is_some());
        let block = hit.unwrap();
        assert_eq!(block.x, 5);
        assert_eq!(block.y, 5);
        assert_eq!(block.z, 0);
    }
}
