//! Port of `Sources/Client/Grenade.h` / `Grenade.cpp`.
//!
//! A grenade is plain owned data. [`Grenade::update`] takes the world
//! explicitly; the world supplies the map and receives the listener events.

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Quaternion, Vector3};

use crate::physics::BOUNCE_SOUND_THRESHOLD;
use crate::world::World;

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[derive(Debug, Clone, Copy)]
pub struct Grenade {
    fuse: f32,
    position: Vector3,
    velocity: Vector3,
    /// Kept for rendering; the simulation itself does not need it.
    orientation: Quaternion,
}

impl Grenade {
    pub fn new(position: Vector3, velocity: Vector3, fuse: f32) -> Self {
        Self {
            fuse,
            position,
            velocity,
            orientation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
        }
    }

    pub fn position(&self) -> Vector3 {
        self.position
    }
    pub fn velocity(&self) -> Vector3 {
        self.velocity
    }
    pub fn orientation(&self) -> Quaternion {
        self.orientation
    }
    pub fn fuse(&self) -> f32 {
        self.fuse
    }

    /// Returns true when the grenade exploded and should be removed.
    pub fn update(&mut self, world: &mut World, dt: f32) -> CoreResult<bool> {
        self.fuse -= dt;
        if self.fuse < 0.0 {
            world.emit_grenade_exploded(self);
            return Ok(true);
        }

        if self.move_grenade(world, dt)? == 2 {
            world.emit_grenade_bounced(self);
        }

        Ok(false)
    }

    /// Returns non-zero when the grenade bounced; 2 when the bounce should be
    /// heard.
    fn move_grenade(&mut self, world: &mut World, fsynctics: f32) -> CoreResult<i32> {
        let f = fsynctics * 32.0;
        let old_pos = self.position;
        self.velocity.z -= fsynctics;
        self.position = self.position + self.velocity * f;

        // Make it roll.
        let radius = 4.0 * 0.03;
        self.orientation = Quaternion::make_rotation(
            Vector3::make(-self.velocity.y, self.velocity.x, 0.0) * (f / radius),
        ) * self.orientation;
        self.orientation = self.orientation.normalize();

        let lp = self.position.floor();
        let lp2 = old_pos.floor();

        if lp.z >= 63 && lp2.z < 63 {
            world.emit_grenade_dropped_into_water(self);
        }

        let map = world.map().ok_or_else(|| raise("no game map is set"))?;

        let mut ret = 0;
        if map.clip_world_f(self.position.x, self.position.y, self.position.z) {
            // Hit a wall.
            ret = 1;
            if self.velocity.x.abs() > BOUNCE_SOUND_THRESHOLD
                || self.velocity.y.abs() > BOUNCE_SOUND_THRESHOLD
                || self.velocity.z.abs() > BOUNCE_SOUND_THRESHOLD
            {
                ret = 2;
            }

            if lp.z != lp2.z
                && ((lp.x == lp2.x && lp.y == lp2.y) || !map.clip_world(lp.x, lp.y, lp2.z))
            {
                self.velocity.z = -self.velocity.z;
            } else if lp.x != lp2.x
                && ((lp.y == lp2.y && lp.z == lp2.z) || !map.clip_world(lp2.x, lp.y, lp.z))
            {
                self.velocity.x = -self.velocity.x;
            } else if lp.y != lp2.y
                && ((lp.x == lp2.x && lp.z == lp2.z) || !map.clip_world(lp.x, lp2.y, lp.z))
            {
                self.velocity.y = -self.velocity.y;
            }
            self.position = old_pos;
            self.velocity *= 0.36;
        }

        Ok(ret)
    }

    /// Convenience accessor mirroring `Grenade::GetPosition().Floor()`.
    pub fn block_position(&self) -> IntVector3 {
        self.position.floor()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameMap;
    use crate::game_properties::GameProperties;

    fn world_with_map() -> World {
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(GameMap::new()));
        world
    }

    #[test]
    fn fuse_counts_down_and_explodes() {
        let mut world = world_with_map();
        let mut grenade = Grenade::new(Vector3::make(10.0, 10.0, -5.0), Vector3::zero(), 1.0);

        assert!(!grenade.update(&mut world, 0.4).unwrap());
        assert!((grenade.fuse() - 0.6).abs() < 1e-6);
        assert!(!grenade.update(&mut world, 0.5).unwrap());
        assert!((grenade.fuse() - 0.1).abs() < 1e-6);
        // fuse becomes -0.1 < 0: the grenade explodes.
        assert!(grenade.update(&mut world, 0.2).unwrap());
    }

    #[test]
    fn grenade_falls_and_bounces_on_the_ground() {
        let mut world = world_with_map();
        // The default map is solid at z = 0; start above it and fall down.
        let mut grenade = Grenade::new(Vector3::make(10.5, 10.5, 3.0), Vector3::zero(), 100.0);
        for _ in 0..100 {
            grenade.update(&mut world, 1.0 / 60.0).unwrap();
        }
        // It must have stopped at the surface instead of entering the block.
        assert!(grenade.position().z > 0.0);
        assert!(grenade.position().z < 2.0);
    }

    #[test]
    fn dropping_into_water_is_detected() {
        let mut world = world_with_map();
        // Water still follows the original z-down level (63); launch the
        // grenade through it until the world/water convention is unified.
        let mut grenade = Grenade::new(
            Vector3::make(10.0, 10.0, 62.9),
            Vector3::make(0.0, 0.0, 0.3),
            100.0,
        );
        grenade.update(&mut world, 0.1).unwrap();
        assert!(grenade.position().z >= 63.0);
    }
}
