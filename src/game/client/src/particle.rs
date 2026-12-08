//! Port of `Sources/Client/ParticleSpriteEntity.h` / `ParticleSpriteEntity.cpp`.
//!
//! A particle sprite is a camera-facing billboard with a short lifetime,
//! optional gravity, damping, growth and spinning. The original also holds an
//! image handle and draws itself; this port keeps the particle state and the
//! collision behaviour, and exposes the fade so the renderer can tint it.

use osp_core::math::{Vector3, Vector4};

use crate::local_entity::MapClip;

/// Downward acceleration shared with the other client effects.
pub const PARTICLE_GRAVITY: f32 = 32.0;
/// Velocity kept after a weak bounce.
pub const PARTICLE_BOUNCE_DAMPING: f32 = 0.36;

/// What a particle does when it enters a solid voxel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockHitAction {
    /// Disappear on contact.
    Delete,
    /// Pass through the map.
    Ignore,
    /// Reflect off the block and keep the particle alive.
    BounceWeak,
}

/// Plain particle state: position, velocity, colour, size and lifetime.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    pub position: Vector3,
    pub velocity: Vector3,
    pub color: Vector4,
    /// Sprite radius in world units.
    pub size: f32,
    pub lifetime: f32,
    pub age: f32,
}

impl Particle {
    pub fn new(
        position: Vector3,
        velocity: Vector3,
        color: Vector4,
        size: f32,
        lifetime: f32,
    ) -> Self {
        Self {
            position,
            velocity,
            color,
            size,
            lifetime,
            age: 0.0,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.age <= self.lifetime
    }

    /// Moves the particle under gravity without any map interaction.
    pub fn integrate(&mut self, dt: f32, gravity_scale: f32) {
        self.age += dt;
        self.position += self.velocity * dt;
        self.velocity.z += PARTICLE_GRAVITY * dt * gravity_scale;
    }

    /// Fade factor for a particle with the given fade-in/fade-out durations.
    pub fn fade_alpha(&self, fade_in: f32, fade_out: f32) -> f32 {
        let mut fade = 1.0;
        if fade_in > 0.0 && self.age < fade_in {
            fade *= self.age / fade_in;
        }
        if fade_out > 0.0 && self.age > self.lifetime - fade_out {
            fade *= (self.lifetime - self.age) / fade_out;
        }
        fade.clamp(0.0, 1.0)
    }
}

/// Port of `ParticleSpriteEntity`: a [`Particle`] plus sprite dynamics.
#[derive(Debug, Clone, Copy)]
pub struct ParticleSpriteEntity {
    pub particle: Particle,
    radius_velocity: f32,
    /// Sprite rotation in radians.
    angle: f32,
    rotation_velocity: f32,
    velocity_damp: f32,
    radius_damp: f32,
    gravity_scale: f32,
    fade_in_duration: f32,
    fade_out_duration: f32,
    additive: bool,
    block_hit_action: BlockHitAction,
}

impl ParticleSpriteEntity {
    pub fn new(color: Vector4) -> Self {
        Self {
            particle: Particle::new(Vector3::zero(), Vector3::zero(), color, 1.0, 1.0),
            radius_velocity: 0.0,
            angle: 0.0,
            rotation_velocity: 0.0,
            velocity_damp: 1.0,
            radius_damp: 1.0,
            gravity_scale: 1.0,
            fade_in_duration: 0.1,
            fade_out_duration: 0.5,
            additive: false,
            block_hit_action: BlockHitAction::Delete,
        }
    }

    pub fn set_life_time(&mut self, lifetime: f32, fade_in: f32, fade_out: f32) {
        self.particle.lifetime = lifetime;
        self.fade_in_duration = fade_in;
        self.fade_out_duration = fade_out;
    }

    pub fn set_trajectory(
        &mut self,
        position: Vector3,
        velocity: Vector3,
        velocity_damp: f32,
        gravity_scale: f32,
    ) {
        self.particle.position = position;
        self.particle.velocity = velocity;
        self.velocity_damp = velocity_damp;
        self.gravity_scale = gravity_scale;
    }

    pub fn set_rotation(&mut self, initial_angle: f32, angle_velocity: f32) {
        self.angle = initial_angle;
        self.rotation_velocity = angle_velocity;
    }

    pub fn set_radius(&mut self, initial_radius: f32, radius_velocity: f32, radius_damp: f32) {
        self.particle.size = initial_radius;
        self.radius_velocity = radius_velocity;
        self.radius_damp = radius_damp;
    }

    pub fn set_block_hit_action(&mut self, action: BlockHitAction) {
        self.block_hit_action = action;
    }

    pub fn block_hit_action(&self) -> BlockHitAction {
        self.block_hit_action
    }

    pub fn set_additive(&mut self, additive: bool) {
        self.additive = additive;
    }

    pub fn is_additive(&self) -> bool {
        self.additive
    }

    pub fn set_color(&mut self, color: Vector4) {
        self.particle.color = color;
    }

    pub fn position(&self) -> Vector3 {
        self.particle.position
    }

    pub fn velocity(&self) -> Vector3 {
        self.particle.velocity
    }

    pub fn color(&self) -> Vector4 {
        self.particle.color
    }

    pub fn size(&self) -> f32 {
        self.particle.size
    }

    pub fn set_size(&mut self, size: f32) {
        self.particle.size = size;
    }

    pub fn lifetime(&self) -> f32 {
        self.particle.lifetime
    }

    pub fn age(&self) -> f32 {
        self.particle.age
    }

    pub fn angle(&self) -> f32 {
        self.angle
    }

    pub fn fade_alpha(&self) -> f32 {
        self.particle
            .fade_alpha(self.fade_in_duration, self.fade_out_duration)
    }

    /// Advances the particle. Returns `false` once it expired or hit a block
    /// with [`BlockHitAction::Delete`].
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        let last_pos = self.particle.position;

        self.particle.age += dt;
        if self.particle.age > self.particle.lifetime {
            return false;
        }

        self.particle.position += self.particle.velocity * dt;
        self.particle.velocity.z += PARTICLE_GRAVITY * dt * self.gravity_scale;

        if self.block_hit_action != BlockHitAction::Ignore
            && map.clip_world_point(self.particle.position)
        {
            if self.block_hit_action == BlockHitAction::Delete {
                return false;
            }

            let lp2 = last_pos.floor();
            let lp = self.particle.position.floor();
            if lp.z != lp2.z
                && ((lp.x == lp2.x && lp.y == lp2.y) || !map.clip_world(lp.x, lp.y, lp2.z))
            {
                self.particle.velocity.z = -self.particle.velocity.z;
            } else if lp.x != lp2.x
                && ((lp.y == lp2.y && lp.z == lp2.z) || !map.clip_world(lp2.x, lp.y, lp.z))
            {
                self.particle.velocity.x = -self.particle.velocity.x;
            } else if lp.y != lp2.y
                && ((lp.x == lp2.x && lp.z == lp2.z) || !map.clip_world(lp.x, lp2.y, lp.z))
            {
                self.particle.velocity.y = -self.particle.velocity.y;
            }

            self.particle.velocity *= PARTICLE_BOUNCE_DAMPING;
            self.particle.position = last_pos;
        }

        if self.radius_velocity != 0.0 {
            self.particle.size += self.radius_velocity * dt;
        }
        if self.rotation_velocity != 0.0 {
            self.angle += self.rotation_velocity * dt;
        }
        if self.velocity_damp != 1.0 {
            self.particle.velocity *= self.velocity_damp.powf(dt);
        }
        if self.radius_damp != 1.0 {
            self.radius_velocity *= self.radius_damp.powf(dt);
        }

        true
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
    fn particle_moves_and_ages() {
        let mut particle = Particle::new(
            Vector3::zero(),
            Vector3::make(2.0, 0.0, 0.0),
            Vector4::default(),
            0.5,
            1.0,
        );
        particle.integrate(0.5, 0.0);
        assert_eq!(particle.position, Vector3::make(1.0, 0.0, 0.0));
        assert_eq!(particle.age, 0.5);
        assert!(particle.is_alive());

        particle.integrate(0.6, 0.0);
        assert!(!particle.is_alive());
    }

    #[test]
    fn sprite_particle_falls_grows_and_expires() {
        let mut entity = ParticleSpriteEntity::new(Vector4::make(1.0, 0.5, 0.25, 1.0));
        entity.set_trajectory(Vector3::make(0.0, 0.0, -2.0), Vector3::zero(), 1.0, 1.0);
        entity.set_radius(0.25, 0.5, 1.0);
        entity.set_life_time(2.0, 0.0, 0.5);
        entity.set_block_hit_action(BlockHitAction::Ignore);

        assert!(entity.update(0.5, &floor));
        assert!(entity.position().z >= -2.0);
        assert!(entity.velocity().z > 0.0);
        assert!(entity.size() > 0.25);
        assert!(entity.fade_alpha() > 0.0);

        assert!(entity.update(1.4, &floor));
        assert!(!entity.update(0.2, &floor));
    }

    #[test]
    fn particle_bounces_weakly_off_the_floor() {
        let mut entity = ParticleSpriteEntity::new(Vector4::make(1.0, 1.0, 1.0, 1.0));
        entity.set_trajectory(
            Vector3::make(10.5, 10.5, -0.25),
            Vector3::make(0.0, 0.0, 4.0),
            1.0,
            1.0,
        );
        entity.set_life_time(5.0, 0.0, 1.0);
        entity.set_block_hit_action(BlockHitAction::BounceWeak);

        let mut bounced = false;
        for _ in 0..30 {
            assert!(entity.update(0.05, &floor));
            if entity.velocity().z < 0.0 && entity.position().z < 0.0 {
                bounced = true;
                break;
            }
        }
        assert!(bounced, "particle never bounced");
        // Damped by the weak-bounce coefficient.
        assert!(entity.velocity().length() < 4.0);
    }
}
