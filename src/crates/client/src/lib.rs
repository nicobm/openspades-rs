//! OpenSpades client simulation crate.
//!
//! This crate translates the client-side simulation cluster: the destructible
//! voxel terrain ([`game_map::GameMap`]), its connectivity bookkeeping
//! ([`game_map_wrapper::GameMapWrapper`]), and the world, player, weapon and
//! grenade simulation ([`world::World`], [`player::Player`], [`weapon::Weapon`],
//! [`grenade::Grenade`]). Rendering and audio are separate crates; the world
//! only publishes events and dirty chunks for them.

pub mod camera_mode;
pub mod game_map;
pub mod game_map_loader;
pub mod game_map_wrapper;
pub mod game_mode;
pub mod game_properties;
pub mod grenade;
pub mod listener;
pub mod noise;
pub mod physics;
pub mod player;
pub mod scene;
pub mod voxel_model_loader;
pub mod weapon;
pub mod world;

pub use camera_mode::ClientCameraMode;
pub use game_map::{GameMap, GameMapListener, RayCastResult};
pub use game_map_loader::GameMapLoader;
pub use game_map_wrapper::{CellPos, GameMapWrapper};
pub use game_mode::{
    BasicGameMode, CtfGameMode, CtfTeam, GameMode, GameModeType, TcGameMode, TcTeam, TcTerritory,
};
pub use game_properties::GameProperties;
pub use grenade::Grenade;
pub use listener::{BuildFailureReason, WorldListener};
pub use noise::{CoherentNoiseSampler1D, GradientCoherentNoiseSampler1D};
pub use physics::{BlockActionType, HitTag, HitType, HurtType, KillType, WeaponType};
pub use player::{HitBoxes, Player, PlayerInput, ToolType, WeaponInput};
pub use scene::SceneDefinition;
pub use voxel_model_loader::load_voxel_model;
pub use weapon::{Weapon, WeaponStats, stats_for};
pub use world::{NUM_PLAYER_SLOTS, PlayerPersistent, Team, WeaponRayCastResult, World};
