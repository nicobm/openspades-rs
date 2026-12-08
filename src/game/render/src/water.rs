//! Transparent water plane at the OpenSpades water level (`z = 63`).
//!
//! The plane covers the whole map with a static vertex/index grid. A time
//! uniform drives a small sine/cosine wave in the vertex shader, and the
//! fragment shader shades the surface blue with a subtle ripple and sun
//! highlight. There is no texture: everything is generated in code.
//!
//! The pipeline uses straight alpha blending, tests depth (so land and models
//! above the surface hide the water correctly) and does not write depth (so
//! the transparent surface never occludes other transparent passes). It is
//! drawn after the opaque passes and before the HUD overlay.

use osp_core::math::Matrix4;
use wgpu::util::DeviceExt;

use crate::models::DEPTH_FORMAT;
use crate::terrain::{MAP_HEIGHT, MAP_WIDTH};

pub const SHADER: &str = include_str!("water.wgsl");

/// OpenSpades water level: blocks at this height form the surface.
pub const WATER_LEVEL: f32 = 63.0;
/// Tiny lift above [`WATER_LEVEL`] so the plane never z-fights with a terrain
/// top face at exactly `z = 63`, while still sitting below the top of the
/// surface blocks (`z = 64`).
pub const WATER_SURFACE_OFFSET: f32 = 0.05;
/// Grid resolution of the default water plane (cells per map axis).
pub const DEFAULT_RESOLUTION: u32 = 64;

/// Tunable water appearance and animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterSettings {
    /// World-space height of the plane.
    pub level: f32,
    /// Straight-alpha surface color.
    pub color: [f32; 4],
    /// Peak wave height in blocks.
    pub wave_amplitude: f32,
    /// Wave number: larger values give shorter waves.
    pub wave_frequency: f32,
    /// Animation speed in radians per second.
    pub wave_speed: f32,
    /// Direction towards the sun, used for the small specular highlight.
    pub sun_direction: [f32; 3],
    /// Grid cells per map axis (`1..=256`; clamped by the builder).
    pub resolution: u32,
}

impl Default for WaterSettings {
    fn default() -> Self {
        Self {
            level: WATER_LEVEL,
            color: [0.06, 0.26, 0.48, 0.72],
            wave_amplitude: 0.06,
            wave_frequency: 0.12,
            wave_speed: 1.2,
            sun_direction: [0.35, 0.45, 0.82],
            resolution: DEFAULT_RESOLUTION,
        }
    }
}

impl WaterSettings {
    /// Clamps the settings into values the shader and builder can handle.
    pub fn sanitized(mut self) -> Self {
        if !self.level.is_finite() {
            self.level = WATER_LEVEL;
        }
        if !self.wave_amplitude.is_finite() {
            self.wave_amplitude = 0.0;
        }
        self.wave_amplitude = self.wave_amplitude.max(0.0);
        if !self.wave_frequency.is_finite() {
            self.wave_frequency = 0.0;
        }
        if !self.wave_speed.is_finite() {
            self.wave_speed = 0.0;
        }
        for channel in &mut self.color {
            if !channel.is_finite() {
                *channel = 0.0;
            }
            *channel = channel.clamp(0.0, 1.0);
        }
        self.resolution = self.resolution.clamp(1, 256);
        self
    }

    /// The water height at `(x, y)` and `time` (seconds).
    ///
    /// Mirrors the vertex shader exactly; a pure helper so the wave can be
    /// tested without a GPU.
    pub fn wave_offset(&self, x: f32, y: f32, time: f32) -> f32 {
        if self.wave_amplitude == 0.0 || !x.is_finite() || !y.is_finite() || !time.is_finite() {
            return 0.0;
        }
        let phase_x = x * self.wave_frequency + time * self.wave_speed;
        let phase_y = y * self.wave_frequency * 0.8 + time * self.wave_speed * 0.6;
        self.wave_amplitude * phase_x.sin() * phase_y.cos()
    }
}

/// Vertex data for the water plane.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WaterMesh {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl WaterMesh {
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() || self.indices.is_empty()
    }

    /// Number of triangles the mesh draws.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Builds a grid over `width` x `height` world units at `settings.level`.
///
/// The resolution is clamped, so a zero or absurd value cannot panic or
/// allocate unbounded memory. A non-positive extent still produces a valid
/// (degenerate) mesh.
pub fn build_water_mesh(settings: &WaterSettings, width: f32, height: f32) -> WaterMesh {
    let settings = (*settings).sanitized();
    let cells = settings.resolution as usize;
    let columns = cells + 1;
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    let surface = settings.level + WATER_SURFACE_OFFSET;

    let mut mesh = WaterMesh {
        vertices: Vec::with_capacity(columns * columns),
        indices: Vec::with_capacity(cells * cells * 6),
    };

    for row in 0..=cells {
        let y = height * (row as f32 / cells as f32);
        for column in 0..=cells {
            let x = width * (column as f32 / cells as f32);
            mesh.vertices.push([x, y, surface]);
        }
    }

    for row in 0..cells {
        for column in 0..cells {
            let base = (row * columns + column) as u32;
            let right = base + 1;
            let down = base + columns as u32;
            let down_right = down + 1;
            mesh.indices
                .extend_from_slice(&[base, right, down_right, base, down_right, down]);
        }
    }

    mesh
}

/// The default 512x512 map-sized water mesh.
pub fn default_water_mesh(settings: &WaterSettings) -> WaterMesh {
    build_water_mesh(settings, MAP_WIDTH as f32, MAP_HEIGHT as f32)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterUniforms {
    view_proj: [f32; 16],
    time: [f32; 4],
    color: [f32; 4],
    /// `x` = amplitude, `y` = frequency, `z` = speed, `w` = level.
    params: [f32; 4],
    sun_direction: [f32; 4],
    camera_position: [f32; 4],
}

impl WaterUniforms {
    fn new(
        view_projection: &Matrix4,
        camera_position: [f32; 3],
        settings: &WaterSettings,
        time: f32,
    ) -> Self {
        let sun = crate::sky::normalize(settings.sun_direction).unwrap_or([0.0, 0.0, 1.0]);
        Self {
            view_proj: view_projection.m,
            time: [time.max(0.0), 0.0, 0.0, 0.0],
            color: settings.color,
            params: [
                settings.wave_amplitude,
                settings.wave_frequency,
                settings.wave_speed,
                settings.level,
            ],
            sun_direction: [sun[0], sun[1], sun[2], 0.0],
            camera_position: [
                camera_position[0],
                camera_position[1],
                camera_position[2],
                1.0,
            ],
        }
    }
}

/// GPU resources for the water plane.
pub struct WaterRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    settings: WaterSettings,
}

impl WaterRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_settings(device, format, WaterSettings::default())
    }

    pub fn with_settings(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        settings: WaterSettings,
    ) -> Self {
        let settings = settings.sanitized();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water uniforms"),
            size: std::mem::size_of::<WaterUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 3]>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x3,
                        offset: 0,
                        shader_location: 0,
                    }],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            // Transparent surface: depth-tested against the opaque world, but
            // it must not write depth or hide other transparent passes.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let (vertex_buffer, index_buffer, index_count) = create_plane_buffers(device, &settings);

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
            vertex_buffer,
            index_buffer,
            index_count,
            settings,
        }
    }

    pub fn settings(&self) -> &WaterSettings {
        &self.settings
    }

    /// Replaces the settings and rebuilds the plane if the grid changed.
    pub fn set_settings(&mut self, device: &wgpu::Device, settings: WaterSettings) {
        let settings = settings.sanitized();
        let rebuild = settings.resolution != self.settings.resolution
            || settings.level != self.settings.level;
        self.settings = settings;
        if rebuild {
            let (vertex_buffer, index_buffer, index_count) =
                create_plane_buffers(device, &self.settings);
            self.vertex_buffer = vertex_buffer;
            self.index_buffer = index_buffer;
            self.index_count = index_count;
        }
    }

    /// Records the water pass. Call after the opaque passes and before the HUD
    /// overlay; the color and depth attachments are loaded, not cleared.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        view_projection: &Matrix4,
        camera_position: [f32; 3],
        time: f32,
    ) {
        if self.index_count == 0 {
            return;
        }
        let uniforms = WaterUniforms::new(view_projection, camera_position, &self.settings, time);
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

fn create_plane_buffers(
    device: &wgpu::Device,
    settings: &WaterSettings,
) -> (wgpu::Buffer, wgpu::Buffer, u32) {
    let mesh = default_water_mesh(settings);
    // The grid builder never returns an empty mesh (at least one cell), but a
    // degenerate triangle keeps `create_buffer_init` happy if that ever
    // changes.
    let (vertices, indices) = if mesh.is_empty() {
        (vec![[0.0f32; 3]], vec![0u32, 0, 0])
    } else {
        (mesh.vertices, mesh.indices)
    };
    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("water vertices"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("water indices"),
        contents: bytemuck::cast_slice(&indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    (vertex_buffer, index_buffer, indices.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mesh_is_a_grid_at_the_water_level() {
        let settings = WaterSettings::default();
        let mesh = default_water_mesh(&settings);
        let cells = settings.resolution as usize;
        assert_eq!(mesh.vertices.len(), (cells + 1) * (cells + 1));
        assert_eq!(mesh.indices.len(), cells * cells * 6);
        assert_eq!(mesh.triangle_count(), cells * cells * 2);
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v[2] == WATER_LEVEL + WATER_SURFACE_OFFSET)
        );
        assert!(mesh.vertices.iter().all(|v| v[0] <= MAP_WIDTH as f32));
        assert!(mesh.vertices.iter().all(|v| v[1] <= MAP_HEIGHT as f32));
    }

    #[test]
    fn mesh_indices_stay_in_bounds() {
        let settings = WaterSettings {
            resolution: 3,
            ..Default::default()
        };
        let mesh = build_water_mesh(&settings, 8.0, 4.0);
        let limit = mesh.vertices.len() as u32;
        assert!(mesh.indices.iter().all(|index| *index < limit));
        assert_eq!(mesh.vertices.len(), 16);
        assert_eq!(mesh.indices.len(), 9 * 6);
    }

    #[test]
    fn a_zero_resolution_is_clamped_and_does_not_panic() {
        let settings = WaterSettings {
            resolution: 0,
            ..Default::default()
        };
        let mesh = build_water_mesh(&settings, 4.0, 4.0);
        // One cell: four corners, two triangles.
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(mesh.indices.len(), 6);
        assert_eq!(settings.sanitized().resolution, 1);
    }

    #[test]
    fn non_finite_extents_produce_finite_vertices() {
        let settings = WaterSettings::default();
        let mesh = build_water_mesh(&settings, f32::NAN, f32::INFINITY);
        assert!(mesh.vertices.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn the_wave_stays_within_its_amplitude_and_animates() {
        let settings = WaterSettings::default();
        let mut distinct = false;
        let before = settings.wave_offset(10.0, 20.0, 0.0);
        for step in 0..64 {
            let time = step as f32 * 0.25;
            let offset = settings.wave_offset(10.0, 20.0, time);
            assert!(offset.abs() <= settings.wave_amplitude + 1e-6);
            if (offset - before).abs() > 1e-5 {
                distinct = true;
            }
        }
        assert!(distinct, "the wave should move over time");
    }

    #[test]
    fn a_zero_amplitude_wave_is_flat() {
        let settings = WaterSettings {
            wave_amplitude: 0.0,
            ..Default::default()
        };
        assert_eq!(settings.wave_offset(123.0, 45.0, 7.0), 0.0);
    }

    #[test]
    fn shader_exposes_both_entry_points() {
        assert!(SHADER.contains("fn vs_main"));
        assert!(SHADER.contains("fn fs_main"));
    }

    #[test]
    fn uniform_layout_matches_the_shader() {
        assert_eq!(std::mem::size_of::<WaterUniforms>(), 64 + 5 * 16);
    }
}
