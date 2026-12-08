//! OpenSpades renderer, rewritten on `wgpu`.
//!
//! `wgpu` uses Vulkan on Linux. The C++ renderer (`Sources/Draw`) is replaced
//! pass by pass: terrain, water, models, sprites, shadows and post-processing.
//! Shaders are WGSL; the original GLSL shaders are translated with `naga`.

pub mod camera;
pub mod device;
pub mod headless;
pub mod renderer;
pub mod terrain;

pub use camera::Camera;
pub use device::Gpu;
pub use headless::{render as render_headless, HeadlessImage};
pub use renderer::Renderer;
pub use terrain::{build_terrain_mesh, build_terrain_mesh_region, TerrainMesh, TerrainVertex};
