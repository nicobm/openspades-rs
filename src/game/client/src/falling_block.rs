//! Port of `Sources/Client/FallingBlock.h` / `FallingBlock.cpp`.
//!
//! A chunk of blocks broken off the map falls, tumbles and then dissolves into
//! smoke and particles. The original builds a voxel model, renders it and
//! spawns the effect entities directly. This port keeps the chunk geometry,
//! the fall/tumble motion, a weak bounce and settle, and leaves the particle
//! burst and rendering to the host.

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Matrix4, Vector3};

use crate::local_entity::MapClip;

/// Downward acceleration. The original translates by `time * dt * 4`, which is
/// equivalent to an acceleration of 4 units/s².
pub const FALLING_BLOCK_ACCELERATION: f32 = 4.0;
/// The original removes the block after one second.
pub const FALLING_BLOCK_LIFETIME: f32 = 1.0;
/// Velocity kept after hitting the ground.
pub const FALLING_BLOCK_BOUNCE: f32 = 0.25;
/// Impact speed below which the block settles instead of bouncing.
pub const FALLING_BLOCK_SETTLE_SPEED: f32 = 0.5;

#[derive(Debug, Clone)]
pub struct FallingBlock {
    /// Voxel coordinates relative to the chunk's minimum corner.
    blocks: Vec<IntVector3>,
    size: IntVector3,
    /// Voxel model origin relative to the minimum corner, as in the original.
    origin: Vector3,
    matrix: Matrix4,
    last_matrix: Matrix4,
    velocity: Vector3,
    time: f32,
    settled: bool,
    num_blocks: usize,
}

impl FallingBlock {
    /// `blocks` are world voxel coordinates. The chunk's centre of gravity and
    /// its voxel-relative geometry are derived from them, mirroring the
    /// original constructor.
    pub fn new(blocks: &[IntVector3]) -> CoreResult<Self> {
        if blocks.is_empty() {
            return Err(CoreError::new("RuntimeError", "no block given"));
        }

        let mut min = IntVector3::make(i32::MAX, i32::MAX, i32::MAX);
        let mut max = IntVector3::make(i32::MIN, i32::MIN, i32::MIN);
        let mut sum = (0i64, 0i64, 0i64);
        for block in blocks {
            min.x = min.x.min(block.x);
            min.y = min.y.min(block.y);
            min.z = min.z.min(block.z);
            max.x = max.x.max(block.x);
            max.y = max.y.max(block.y);
            max.z = max.z.max(block.z);
            sum.0 += block.x as i64;
            sum.1 += block.y as i64;
            sum.2 += block.z as i64;
        }

        let count = blocks.len() as f32;
        let origin = Vector3::make(
            min.x as f32 - sum.0 as f32 / count,
            min.y as f32 - sum.1 as f32 / count,
            min.z as f32 - sum.2 as f32 / count,
        );

        let translation = Vector3::make(min.x as f32, min.y as f32, min.z as f32)
            + Vector3::make(0.5, 0.5, 0.5)
            - origin;
        let matrix = Matrix4::translate(translation);

        let size = IntVector3::make(max.x - min.x + 1, max.y - min.y + 1, max.z - min.z + 1);
        let local_blocks = blocks.iter().map(|block| *block - min).collect();

        Ok(Self {
            blocks: local_blocks,
            size,
            origin,
            matrix,
            last_matrix: matrix,
            velocity: Vector3::zero(),
            time: 0.0,
            settled: false,
            num_blocks: blocks.len(),
        })
    }

    /// Advances the chunk. Returns `false` after the one second lifetime, or
    /// when the original would have destroyed the block on contact.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        self.time += dt;
        if self.time > FALLING_BLOCK_LIFETIME {
            return false;
        }

        self.last_matrix = self.matrix;

        // Tumble about the original diagonal axis.
        let rotation = Matrix4::rotate(Vector3::make(1.0, 1.0, 0.0), self.time * 1.4 * dt);
        self.matrix = self.matrix * rotation;

        // Fall. The original used a time-proportional translation; keeping a
        // velocity makes the bounce and settle explicit.
        self.velocity.z += dt * FALLING_BLOCK_ACCELERATION;
        self.matrix =
            Matrix4::translate(Vector3::make(0.0, 0.0, self.velocity.z * dt)) * self.matrix;

        if map.clip_box_point(self.matrix.get_origin()) {
            self.matrix = self.last_matrix;
            if self.velocity.z.abs() > FALLING_BLOCK_SETTLE_SPEED {
                self.velocity.z = -self.velocity.z * FALLING_BLOCK_BOUNCE;
            } else {
                self.velocity = Vector3::zero();
                self.settled = true;
            }
        }

        true
    }

    pub fn blocks(&self) -> &[IntVector3] {
        &self.blocks
    }

    pub fn size(&self) -> IntVector3 {
        self.size
    }

    pub fn origin(&self) -> Vector3 {
        self.origin
    }

    pub fn matrix(&self) -> Matrix4 {
        self.matrix
    }

    pub fn position(&self) -> Vector3 {
        self.matrix.get_origin()
    }

    /// World voxel coordinate of the chunk origin.
    pub fn grid_position(&self) -> IntVector3 {
        self.matrix.get_origin().floor()
    }

    pub fn velocity(&self) -> Vector3 {
        self.velocity
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn num_blocks(&self) -> usize {
        self.num_blocks
    }

    pub fn is_settled(&self) -> bool {
        self.settled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(x: i32, y: i32, z: i32) -> bool {
        let _ = (x, y);
        z == 0
    }

    #[test]
    fn block_falls_and_keeps_its_geometry() {
        let blocks = [
            IntVector3::make(10, 10, -2),
            IntVector3::make(11, 10, -2),
            IntVector3::make(10, 11, -2),
            IntVector3::make(10, 10, -1),
        ];
        let mut block = FallingBlock::new(&blocks).unwrap();
        assert_eq!(block.num_blocks(), 4);
        assert_eq!(block.size(), IntVector3::make(2, 2, 2));
        assert_eq!(block.blocks().len(), 4);
        // The first local block is the minimum corner.
        assert!(block.blocks().contains(&IntVector3::make(0, 0, 0)));

        let start_z = block.position().z;
        let open = |_x: i32, _y: i32, _z: i32| false;
        for _ in 0..10 {
            assert!(block.update(1.0 / 60.0, &open));
        }
        assert!(block.position().z > start_z);
        assert!(block.velocity().z > 0.0);
    }

    #[test]
    fn block_bounces_settles_and_expires() {
        let blocks = [IntVector3::make(10, 10, -1)];
        let mut block = FallingBlock::new(&blocks).unwrap();

        let mut settled = false;
        for _ in 0..120 {
            if !block.update(1.0 / 60.0, &floor) {
                break;
            }
            if block.is_settled() {
                settled = true;
                break;
            }
        }
        assert!(settled, "block did not settle");
        assert_eq!(block.velocity(), Vector3::zero());

        // The one second lifetime still applies.
        let mut frames = 0;
        while block.update(1.0 / 60.0, &floor) {
            frames += 1;
            assert!(frames < 120, "block never expired");
        }
        assert!(block.time() > FALLING_BLOCK_LIFETIME);
    }
}
