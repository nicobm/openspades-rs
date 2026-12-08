//! Port of `Sources/Client/SmokeSpriteEntity.h` / `SmokeSpriteEntity.cpp`.
//!
//! Smoke sprites reuse the particle simulation and animate a pre-rendered
//! sprite sequence. The original registers a 180-frame steady sequence and a
//! 48-frame explosion sequence from the renderer. This port tracks the frame
//! index and the particle state; the renderer maps the frame index to its own
//! texture.

use osp_core::math::Vector4;

use crate::local_entity::MapClip;
use crate::particle::{Particle, ParticleSpriteEntity};

/// Number of frames in the steady smoke sequence.
pub const STEADY_FRAME_COUNT: f32 = 180.0;
/// Number of frames in the explosion smoke sequence.
pub const EXPLOSION_FRAME_COUNT: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmokeType {
    Steady,
    Explosion,
}

/// A smoke puff: a particle sprite plus the animation cursor.
#[derive(Debug, Clone, Copy)]
pub struct SmokeSpriteEntity {
    pub particle: ParticleSpriteEntity,
    frame: f32,
    fps: f32,
    kind: SmokeType,
}

impl SmokeSpriteEntity {
    pub fn new(color: Vector4, fps: f32) -> Self {
        Self::with_type(color, fps, SmokeType::Steady)
    }

    pub fn with_type(color: Vector4, fps: f32, kind: SmokeType) -> Self {
        Self {
            particle: ParticleSpriteEntity::new(color),
            frame: 0.0,
            fps,
            kind,
        }
    }

    /// Advances the animation and the underlying particle. Returns `false`
    /// when the particle expired or an explosion sequence finished.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        self.frame += dt * self.fps;
        match self.kind {
            SmokeType::Steady => {
                self.frame %= STEADY_FRAME_COUNT;
            }
            SmokeType::Explosion => {
                if self.frame > EXPLOSION_FRAME_COUNT - 1.0 {
                    self.frame = EXPLOSION_FRAME_COUNT - 1.0;
                    return false;
                }
            }
        }
        self.particle.update(dt, map)
    }

    /// The single smoke puff this entity simulates.
    pub fn puffs(&self) -> &[Particle] {
        std::slice::from_ref(&self.particle.particle)
    }

    pub fn frame(&self) -> f32 {
        self.frame
    }

    /// Index into the renderer's smoke sequence.
    pub fn frame_index(&self) -> usize {
        self.frame.floor() as usize
    }

    pub fn fps(&self) -> f32 {
        self.fps
    }

    pub fn kind(&self) -> SmokeType {
        self.kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    #[test]
    fn steady_smoke_wraps_its_animation() {
        let mut smoke = SmokeSpriteEntity::new(Vector4::make(0.5, 0.5, 0.5, 1.0), 180.0);
        smoke.particle.set_life_time(10.0, 0.0, 1.0);
        assert!(smoke.update(1.0, &open));
        assert_eq!(smoke.frame_index(), 0);
        assert!(smoke.frame() < STEADY_FRAME_COUNT);
    }

    #[test]
    fn explosion_smoke_ends_with_its_sequence() {
        let mut smoke = SmokeSpriteEntity::with_type(
            Vector4::make(0.5, 0.5, 0.5, 1.0),
            60.0,
            SmokeType::Explosion,
        );
        smoke.particle.set_life_time(10.0, 0.0, 1.0);

        let mut alive = true;
        let mut frames = 0;
        while alive {
            alive = smoke.update(1.0 / 60.0, &open);
            frames += 1;
            assert!(frames <= 48, "explosion smoke never finished");
        }
        assert!(smoke.frame_index() < 48);
    }
}
