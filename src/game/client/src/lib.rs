//! OpenSpades client simulation crate.
//!
//! This crate translates the client-side simulation cluster: the destructible
//! voxel terrain ([`game_map::GameMap`]), its connectivity bookkeeping
//! ([`game_map_wrapper::GameMapWrapper`]), and the world, player, weapon and
//! grenade simulation ([`world::World`], [`player::Player`], [`weapon::Weapon`],
//! [`grenade::Grenade`]). The short-lived local effects (corpses, tracers, gun
//! casings, falling blocks and particles) live in [`local_entity`] and are
//! updated as pure simulation data. Rendering and audio are separate crates;
//! the world only publishes events and dirty chunks for them.

#![forbid(unsafe_code)]

pub mod camera_mode;
pub mod corpse;
pub mod falling_block;
pub mod game_map;
pub mod game_map_loader;
pub mod game_map_wrapper;
pub mod game_mode;
pub mod game_properties;
pub mod grenade;
pub mod gun_casing;
pub mod listener;
pub mod local_entity;
pub mod noise;
pub mod palette;
pub mod particle;
pub mod physics;
pub mod player;
pub mod scene;
pub mod smoke;
pub mod tracer;
pub mod voxel_model_loader;
pub mod weapon;
pub mod world;

pub use camera_mode::ClientCameraMode;
pub use corpse::{Corpse, NodeType};
pub use falling_block::FallingBlock;
pub use game_map::{GameMap, GameMapListener, RayCastResult};
pub use game_map_loader::GameMapLoader;
pub use game_map_wrapper::{CellPos, GameMapWrapper};
pub use game_mode::{
    BasicGameMode, CtfGameMode, CtfTeam, GameMode, GameModeType, TcGameMode, TcTeam, TcTerritory,
};
pub use game_properties::GameProperties;
pub use grenade::Grenade;
pub use gun_casing::GunCasing;
pub use listener::{BuildFailureReason, WorldListener};
pub use local_entity::{LocalEntity, LocalEntityList, MapClip};
pub use noise::{CoherentNoiseSampler1D, GradientCoherentNoiseSampler1D};
pub use palette::{block_palette, block_palette_index, step_block_palette};
pub use particle::{BlockHitAction, Particle, ParticleSpriteEntity};
pub use physics::{BlockActionType, HitTag, HitType, HurtType, KillType, WeaponType};
pub use player::{HitBoxes, Player, PlayerInput, ToolType, WeaponInput};
pub use scene::SceneDefinition;
pub use smoke::{SmokeSpriteEntity, SmokeType};
pub use tracer::Tracer;
pub use voxel_model_loader::load_voxel_model;
pub use weapon::{Weapon, WeaponStats, stats_for};
pub use world::{NUM_PLAYER_SLOTS, PlayerPersistent, Team, WeaponRayCastResult, World};
