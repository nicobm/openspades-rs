# Glossary

| Original term | Meaning | Rust name |
|---|---|---|
| `Vector2/3/4` | `f32` vectors | `osp_core::math::Vector2/3/4` |
| `IntVector3` | `i32` vector, used for voxel coordinates | `osp_core::math::IntVector3` |
| `Matrix4` | column-major 4×4 transform | `osp_core::math::Matrix4` |
| `Quaternion` | rotation, storage `(i, j, k, real)` | `osp_core::math::Quaternion` |
| `AABB3` / `OBB3` | axis-aligned / oriented bounding box | `osp_core::math::AABB3` / `OBB3` |
| `Plane3` | plane `dot(n, x) + w = 0` | `osp_core::math::Plane3` |
| `SPRaise` | throw a formatted exception | `Err(CoreError::new("RuntimeError", msg))` |
| `Format("{0}", x)` | `{index}` string formatter | `osp_core::strings::format_text` |
| `VoxelModel` | voxel object with per-voxel color/material | `osp_core::voxel::VoxelModel` |
| KV6 | Ace of Spades voxel model format | `VoxelModel::load_kv6` |
| `MaterialType` | voxel material (`Default`, `Emissive`) | `osp_core::voxel::MaterialType` |
| `Bitmap` | RGBA pixel buffer | `osp_core::bitmap::Bitmap` |
| `GameMap` | the world's voxel terrain | `osp_client::game_map::GameMap` |
| `World` | entity container and simulation | `osp_client::world::World` |
| `Player` | one networked player | `osp_client::player::Player` |
| `NetClient` | AoS protocol client | `osp_net::client::NetClient` |
| `GLRenderer` | OpenGL renderer | `osp_render::renderer::Renderer` |
| `IGLDevice` | thin GL API abstraction | `osp_render::device::GlDevice` (via `glow`) |
| `.pak` | zip archive of resources | `osp_core::fs::Pak` |
| `_Tr(...)` | localized text lookup | `osp_core::i18n::get_text` |
| sound effect | a played game sound | `osp_audio::Sfx` |
| mixer | software voice mixer | `osp_audio::Mixer` |
| audio device | system output stream | `osp_audio::AudioEngine` |
