//! Port of `Sources/Client/GunCasing.h` / `GunCasing.cpp`.
//!
//! A spent casing flies out of the weapon, spins, falls, bounces and finally
//! comes to rest. The original also renders a model and plays drop/water
//! sounds; this port keeps the rigid-body simulation and exposes the pose so a
//! renderer can draw the casing. The `drop_sound` flag models the original's
//! `dropSound` handle: the first ground contact consumes it, and only later
//! slow contacts are allowed to stick.

use osp_core::math::{IntVector3, Matrix4, Vector3, sample_random_float};

use crate::local_entity::MapClip;

/// Downward acceleration applied to a casing.
pub const GUNCASING_GRAVITY: f32 = 32.0;
/// Initial speed multiplier for the ejection direction.
pub const GUNCASING_INITIAL_SPEED: f32 = 10.0;
/// Initial spin rate in radians per second.
pub const GUNCASING_ROT_SPEED: f32 = 40.0;
/// Time a casing rests on the ground before it is removed.
pub const GUNCASING_GROUND_TIME: f32 = 2.0;
/// Velocity multiplier applied after a bounce.
pub const GUNCASING_BOUNCE_DAMPING: f32 = 0.2;
/// Water layer; a casing that reaches it is dropped into the water.
pub const GUNCASING_WATER_LEVEL: i32 = 63;

#[derive(Debug, Clone, Copy)]
pub struct GunCasing {
    matrix: Matrix4,
    rot_axis: Vector3,
    velocity: Vector3,
    on_ground: bool,
    ground_pos: IntVector3,
    ground_time: f32,
    rot_speed: f32,
    /// Mirrors the original's `dropSound` pointer: while set, the first ground
    /// contact plays the drop sound and does not stick yet.
    drop_sound: bool,
}

impl GunCasing {
    /// `dir` is the weapon's forward direction and `fly_dir` the ejection
    /// direction, both in world space.
    pub fn new(pos: Vector3, dir: Vector3, fly_dir: Vector3) -> Self {
        let up = Vector3::make(0.0, 0.0, 1.0);
        let right = Vector3::cross(dir, up).normalize();
        let up = Vector3::cross(right, dir);
        let matrix = Matrix4::from_axis(right, dir, up, pos);

        let down = Vector3::make(0.0, 0.0, -1.0);
        let rot_axis = Vector3::cross(down, fly_dir.normalize());

        Self {
            matrix,
            rot_axis,
            velocity: fly_dir * GUNCASING_INITIAL_SPEED,
            on_ground: false,
            ground_pos: IntVector3::default(),
            ground_time: 0.0,
            rot_speed: GUNCASING_ROT_SPEED,
            drop_sound: true,
        }
    }

    /// Advances the casing. Returns `false` when it should be removed: it
    /// reached the water, slid out of a solid cell, or rested too long.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        if self.on_ground {
            self.ground_time += dt;
            if self.ground_time > GUNCASING_GROUND_TIME {
                return false;
            }
            if !map.clip_world(self.ground_pos.x, self.ground_pos.y, self.ground_pos.z) {
                return false;
            }
            return true;
        }

        let last_matrix = self.matrix;

        self.matrix = self.matrix * Matrix4::rotate(self.rot_axis, dt * self.rot_speed);
        self.matrix = Matrix4::translate(self.velocity * dt) * self.matrix;
        self.velocity.z += dt * GUNCASING_GRAVITY;

        let lp = self.matrix.get_origin().floor();
        if lp.z >= GUNCASING_WATER_LEVEL {
            // Dropped into the water; the renderer may spawn splash particles.
            return false;
        }

        if map.clip_world(lp.x, lp.y, lp.z) {
            let lp2 = last_matrix.get_origin().floor();

            if lp.z != lp2.z
                && ((lp.x == lp2.x && lp.y == lp2.y) || !map.clip_world(lp.x, lp.y, lp2.z))
            {
                // A floor or ceiling hit: reflect the vertical velocity.
                self.velocity.z = -self.velocity.z;
                if lp2.z < lp.z {
                    // Ground hit.
                    let slow = self.velocity.length() < 0.5 + dt * 100.0;
                    if slow && !self.drop_sound {
                        self.stick_to_ground(lp);
                    } else {
                        // The host plays the drop sound here; consume it so a
                        // later slow contact can stick.
                        self.drop_sound = false;
                    }
                }
            } else if lp.x != lp2.x
                && ((lp.y == lp2.y && lp.z == lp2.z) || !map.clip_world(lp2.x, lp.y, lp.z))
            {
                self.velocity.x = -self.velocity.x;
            } else if lp.y != lp2.y
                && ((lp.x == lp2.x && lp.z == lp2.z) || !map.clip_world(lp.x, lp2.y, lp.z))
            {
                self.velocity.y = -self.velocity.y;
            } else {
                // Wedged into a corner with no clear reflection axis.
                return false;
            }

            if !self.on_ground {
                // Undo the move and bounce weakly with a new random spin.
                self.matrix = last_matrix;
                self.velocity *= GUNCASING_BOUNCE_DAMPING;
                self.rot_axis = random_axis();
                let r = Vector3::make(
                    sample_random_float() - sample_random_float(),
                    sample_random_float() - sample_random_float(),
                    sample_random_float() - sample_random_float(),
                );
                self.velocity += r * 0.1;
                self.rot_speed *= 0.2;
            }
        }

        true
    }

    fn stick_to_ground(&mut self, ground_pos: IntVector3) {
        self.on_ground = true;
        self.ground_pos = ground_pos;

        // Move the casing to the surface and lay it flat.
        let z = self.matrix.get_origin().z;
        let shift = z - z.floor();
        self.matrix = Matrix4::translate_xyz(0.0, 0.0, -shift) * self.matrix;

        let mut v1 = self.matrix.get_axis(0);
        let mut v2 = self.matrix.get_axis(1);
        v1.z = 0.0;
        v2.z = 0.0;
        v1 = v1.normalize();
        v2 = v2.normalize();

        let v3 = Vector3::cross(v1, v2).normalize();
        v1 = Vector3::cross(v2, v3).normalize();

        self.matrix = Matrix4::from_axis(v1, v2, v3, self.matrix.get_origin());
    }

    pub fn matrix(&self) -> Matrix4 {
        self.matrix
    }

    pub fn position(&self) -> Vector3 {
        self.matrix.get_origin()
    }

    pub fn velocity(&self) -> Vector3 {
        self.velocity
    }

    pub fn rotation_axis(&self) -> Vector3 {
        self.rot_axis
    }

    pub fn rotation_speed(&self) -> f32 {
        self.rot_speed
    }

    pub fn is_on_ground(&self) -> bool {
        self.on_ground
    }

    pub fn ground_time(&self) -> f32 {
        self.ground_time
    }

    pub fn ground_position(&self) -> IntVector3 {
        self.ground_pos
    }

    /// Mirrors the original `dropSound` handle: `false` once the first ground
    /// contact has been reported to the host.
    pub fn drop_sound_pending(&self) -> bool {
        self.drop_sound
    }
}

fn random_axis() -> Vector3 {
    Vector3::make(
        sample_random_float() - sample_random_float(),
        sample_random_float() - sample_random_float(),
        sample_random_float() - sample_random_float(),
    )
    .normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(x: i32, y: i32, z: i32) -> bool {
        let _ = (x, y);
        z == 0
    }

    #[test]
    fn casing_bounces_on_the_floor() {
        // Start just above the floor at z = 0 and let gravity pull it down.
        let mut casing = GunCasing::new(
            Vector3::make(10.5, 10.5, -0.5),
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::zero(),
        );

        // Three 0.1 s steps put the casing into the floor.
        for _ in 0..3 {
            assert!(casing.update(0.1, &floor));
        }

        // The casing is above the ground and moving upwards (negative z).
        assert!(
            casing.velocity().z < 0.0,
            "velocity: {:?}",
            casing.velocity()
        );
        // Bounce damping was applied.
        assert!(casing.velocity().length() < 9.6);
        assert!(!casing.drop_sound_pending());
    }

    #[test]
    fn casing_settles_and_expires_after_resting() {
        let mut casing = GunCasing::new(
            Vector3::make(10.5, 10.5, -1.0),
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::zero(),
        );

        let mut settled = false;
        for _ in 0..600 {
            if !casing.update(1.0 / 60.0, &floor) {
                break;
            }
            if casing.is_on_ground() {
                settled = true;
                break;
            }
        }
        assert!(settled, "casing never came to rest");

        // Two seconds on the ground, then removal.
        let mut frames = 0;
        while casing.update(1.0 / 60.0, &floor) {
            frames += 1;
            assert!(frames < 200, "grounded casing never expired");
        }
        assert!(frames >= 100);
    }

    #[test]
    fn casing_is_removed_by_the_water() {
        let mut casing = GunCasing::new(
            Vector3::make(10.5, 10.5, 55.0),
            Vector3::make(1.0, 0.0, 0.0),
            Vector3::zero(),
        );
        let open = |_x: i32, _y: i32, _z: i32| false;
        let mut alive = true;
        for _ in 0..600 {
            alive = casing.update(1.0 / 30.0, &open);
            if !alive {
                break;
            }
        }
        assert!(!alive);
    }
}
