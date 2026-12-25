//! OpenSpades renderer, rewritten on `wgpu`.
//!
//! `wgpu` uses Vulkan on Linux. The C++ renderer (`Sources/Draw`) is replaced
//! pass by pass: terrain, water, models, sprites, shadows and post-processing.
//! Shaders are WGSL; the original GLSL shaders are translated with `naga`.

#![forbid(unsafe_code)]

pub mod camera;
pub mod device;
pub mod effects;
pub mod headless;
pub mod models;
pub mod overlay;
pub mod renderer;
pub mod sky;
pub mod terrain;
pub mod water;

pub use camera::Camera;
pub use device::Gpu;
pub use effects::{
    CURSOR_COLOR, CURSOR_HIGHLIGHT_COLOR, EffectInstance, EffectMesh, EffectRenderer, EffectVertex,
    MUZZLE_FLASH_COLOR, MUZZLE_FLASH_LIFETIME, MUZZLE_FLASH_SIZE, MuzzleFlash, block_axes,
    block_cursor, build_effect_mesh, build_effect_meshes, muzzle_flash,
};
pub use headless::{HeadlessImage, render as render_headless};
pub use models::{
    MapObjectKind, MapObjectModel, ModelMesh, ModelVertex, PlayerModel, PlayerModelRenderer,
    ViewmodelPose, WeaponKind, build_map_object_mesh, build_player_mesh, build_player_model,
    build_viewmodel, build_viewmodel_posed, team_color, viewmodel_muzzle, viewmodel_muzzle_posed,
};
pub use overlay::OverlayRenderer;
pub use renderer::Renderer;
pub use sky::{SkyRenderer, SkySettings, sky_color};
pub use terrain::{TerrainMesh, TerrainVertex, build_terrain_mesh, build_terrain_mesh_region};
pub use water::{
    WATER_LEVEL, WATER_SURFACE_OFFSET, WaterMesh, WaterRenderer, WaterSettings, build_water_mesh,
    default_water_mesh,
};
