//! Port of `Sources/Client/ILocalEntity.h` plus the collection that owns the
//! short-lived client effects.
//!
//! The original stores renderer and audio references in every entity. This
//! port keeps the entities as pure simulation data and hands collision in as a
//! [`MapClip`], which only has to answer "is this voxel solid?". Rendering is
//! left to the render crate, and the host owns any audio playback.

use crate::corpse::Corpse;
use crate::falling_block::FallingBlock;
use crate::game_map::{DEFAULT_DEPTH, DEFAULT_HEIGHT, DEFAULT_WIDTH};
use crate::gun_casing::GunCasing;
use crate::particle::ParticleSpriteEntity;
use crate::smoke::SmokeSpriteEntity;
use crate::tracer::Tracer;

/// Collision access for local entities.
///
/// Implementors only have to provide [`MapClip::is_solid`]. The default
/// [`MapClip::clip_box`] and [`MapClip::clip_world`] reproduce the boundary
/// handling of `GameMap::ClipBox` / `GameMap::ClipWorld`, so entities see the
/// same results as they did in the C++ client.
pub trait MapClip {
    /// Returns whether the voxel `(x, y, z)` is solid. Coordinates passed by
    /// the default helpers are always inside the map grid.
    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool;

    /// `GameMap::ClipBox`: out-of-bounds columns count as solid, and so does
    /// everything below the playable depth.
    fn clip_box(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..DEFAULT_WIDTH as i32).contains(&x) || !(0..DEFAULT_HEIGHT as i32).contains(&y) {
            return true;
        }
        if z < 0 {
            return false;
        }
        let mut z = z;
        if z == DEFAULT_DEPTH as i32 - 1 {
            z = DEFAULT_DEPTH as i32 - 2;
        } else if z >= DEFAULT_DEPTH as i32 {
            return true;
        }
        self.is_solid(x, y, z)
    }

    /// `GameMap::ClipWorld`: out-of-bounds columns count as open air, and the
    /// water layer is solid.
    fn clip_world(&self, x: i32, y: i32, z: i32) -> bool {
        if !(0..DEFAULT_WIDTH as i32).contains(&x) || !(0..DEFAULT_HEIGHT as i32).contains(&y) {
            return false;
        }
        if z < 0 {
            return false;
        }
        let mut z = z;
        if z == DEFAULT_DEPTH as i32 - 1 {
            z = DEFAULT_DEPTH as i32 - 2;
        } else if z >= DEFAULT_DEPTH as i32 - 1 {
            return true;
        }
        self.is_solid(x, y, z)
    }

    /// [`MapClip::clip_box`] for a floating point world position.
    fn clip_box_point(&self, point: osp_core::math::Vector3) -> bool {
        self.clip_box(point.floor().x, point.floor().y, point.floor().z)
    }

    /// [`MapClip::clip_world`] for a floating point world position.
    fn clip_world_point(&self, point: osp_core::math::Vector3) -> bool {
        self.clip_world(point.floor().x, point.floor().y, point.floor().z)
    }
}

impl MapClip for crate::game_map::GameMap {
    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        (0..DEFAULT_WIDTH as i32).contains(&x)
            && (0..DEFAULT_HEIGHT as i32).contains(&y)
            && (0..DEFAULT_DEPTH as i32).contains(&z)
            && crate::game_map::GameMap::is_solid(self, x, y, z)
    }
}

impl<F> MapClip for F
where
    F: Fn(i32, i32, i32) -> bool,
{
    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        self(x, y, z)
    }
}

/// A client-side effect that lives outside the persistent world.
///
/// Port of the `ILocalEntity` hierarchy. Every variant keeps its own update
/// rules; [`LocalEntity::update`] is the single dispatch point and returns
/// `false` once the effect must be removed from the scene.
#[derive(Debug, Clone)]
pub enum LocalEntity {
    Corpse(Corpse),
    Tracer(Tracer),
    GunCasing(GunCasing),
    FallingBlock(FallingBlock),
    Particle(ParticleSpriteEntity),
    Smoke(SmokeSpriteEntity),
}

impl LocalEntity {
    /// Advances the entity by `dt` seconds. Returns `false` when the entity
    /// expired (or was destroyed by the map) and should be pruned.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> bool {
        match self {
            LocalEntity::Corpse(corpse) => corpse.update(dt, map),
            LocalEntity::Tracer(tracer) => tracer.update(dt),
            LocalEntity::GunCasing(casing) => casing.update(dt, map),
            LocalEntity::FallingBlock(block) => block.update(dt, map),
            LocalEntity::Particle(particle) => particle.update(dt, map),
            LocalEntity::Smoke(smoke) => smoke.update(dt, map),
        }
    }

    /// The player a corpse belongs to, if this entity is a corpse.
    pub fn player_id(&self) -> Option<i32> {
        match self {
            LocalEntity::Corpse(corpse) => Some(corpse.player_id()),
            _ => None,
        }
    }
}

/// Owns the local entities and keeps them alive while their [`LocalEntity::update`]
/// returns `true`.
#[derive(Debug, Default)]
pub struct LocalEntityList {
    entities: Vec<LocalEntity>,
}

impl LocalEntityList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn push(&mut self, entity: LocalEntity) {
        self.entities.push(entity);
    }

    pub fn extend<I>(&mut self, entities: I)
    where
        I: IntoIterator<Item = LocalEntity>,
    {
        self.entities.extend(entities);
    }

    pub fn clear(&mut self) {
        self.entities.clear();
    }

    pub fn entities(&self) -> &[LocalEntity] {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut [LocalEntity] {
        &mut self.entities
    }

    /// Updates every entity and prunes the ones that expired. Returns the
    /// number of entities removed.
    pub fn update(&mut self, dt: f32, map: &dyn MapClip) -> usize {
        let before = self.entities.len();
        self.entities.retain_mut(|entity| entity.update(dt, map));
        before - self.entities.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osp_core::math::Vector3;

    fn solid_floor(x: i32, y: i32, z: i32) -> bool {
        let _ = (x, y);
        z == 0
    }

    #[test]
    fn clip_helpers_match_the_map_boundary_rules() {
        let clip = solid_floor;
        // Open air above the ground.
        assert!(!clip.clip_box(10, 10, -1));
        assert!(!clip.clip_world(10, 10, -1));
        // The floor voxel is solid for both.
        assert!(clip.clip_box(10, 10, 0));
        assert!(clip.clip_world(10, 10, 0));
        // ClipBox treats columns outside the grid as solid; ClipWorld does not.
        assert!(clip.clip_box(-1, 10, 5));
        assert!(!clip.clip_world(-1, 10, 5));
        assert!(clip.clip_box(DEFAULT_WIDTH as i32, 10, 5));
        assert!(!clip.clip_world(DEFAULT_WIDTH as i32, 10, 5));
        // Below the map ClipBox is solid too.
        assert!(clip.clip_box(10, 10, DEFAULT_DEPTH as i32 + 4));
        assert!(clip.clip_world(10, 10, DEFAULT_DEPTH as i32));
    }

    #[test]
    fn list_updates_and_prunes_expired_entities() {
        let mut list = LocalEntityList::new();
        list.push(LocalEntity::Tracer(Tracer::new(
            Vector3::zero(),
            Vector3::make(1.0, 0.0, 0.0),
            100.0,
        )));
        list.push(LocalEntity::Particle(ParticleSpriteEntity::new(
            osp_core::math::Vector4::make(1.0, 1.0, 1.0, 1.0),
        )));
        assert_eq!(list.len(), 2);

        // The tracer expires after travelling its one unit; the particle has a
        // one second lifetime by default.
        let mut removed = 0;
        for _ in 0..120 {
            removed += list.update(1.0 / 60.0, &solid_floor);
        }
        assert!(removed >= 2);
        assert!(list.is_empty());
    }
}
