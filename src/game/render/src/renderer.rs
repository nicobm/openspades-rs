//! Terrain render pipeline.
//!
//! The map is split into 32×32-column chunks (independent vertex/index
//! buffers). `World` reports dirty 16×16×16 chunk coordinates after block
//! edits; the renderer rebuilds the affected 32×32 chunk and its neighbours so
//! digging and building are visible immediately.

use std::collections::HashSet;

use wgpu::util::DeviceExt;

use crate::camera::Camera;
use crate::device::Gpu;
use crate::effects::{EffectInstance, EffectRenderer};
use crate::models::{
    DEPTH_FORMAT, MapObjectModel, PlayerModel, PlayerModelRenderer, ViewmodelPose, WeaponKind,
};
use crate::overlay::OverlayRenderer;
use crate::sky::{SkyRenderer, SkySettings};
use crate::terrain::{TerrainMesh, TerrainVertex, build_terrain_mesh_region};
use crate::water::{WaterRenderer, WaterSettings};

const CHUNK: i32 = 32;
const CHUNKS_PER_AXIS: i32 = 512 / CHUNK;

pub const SHADER: &str = include_str!("shader.wgsl");

pub type Region = (i32, i32, i32, i32);

struct Chunk {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
}

pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    chunks: Vec<Chunk>,
    full_map: bool,
    depth_view: wgpu::TextureView,
    depth_size: (u32, u32),
    clear: wgpu::Color,
    /// 2D HUD overlay drawn after the terrain pass. Optional: nothing is drawn
    /// unless a bitmap is supplied to [`Renderer::draw_with_overlay`].
    overlay: OverlayRenderer,
    /// Player models and the first-person viewmodel.
    models: PlayerModelRenderer,
    /// Short-lived effects (tracers, casings, particles, smoke, falling blocks).
    effects: EffectRenderer,
    /// Full-screen procedural sky, drawn before the terrain.
    sky: SkyRenderer,
    /// Transparent water plane, drawn after the opaque passes.
    water: WaterRenderer,
    /// Set by [`Renderer::set_sky_enabled`]; when disabled the terrain pass
    /// clears the color target itself, as it did before the sky existed.
    sky_enabled: bool,
    /// Set by [`Renderer::set_water_enabled`].
    water_enabled: bool,
    /// Seconds since the renderer was created, advanced by one 1/60 s step per
    /// encoded frame unless [`Renderer::set_time`] overrides it.
    time: f32,
    /// Encoded frame counter (kept for callers that prefer frame numbers).
    frame: u64,
}

impl Renderer {
    pub fn new(gpu: &Gpu, map: &osp_client::GameMap) -> Result<Self, String> {
        Self::with_device(&gpu.device, gpu.config.format, map, None)
    }

    /// Builds the pipeline for an arbitrary color target format. `region`
    /// limits mesh generation to a rectangle of the map (used by the headless
    /// renderer to keep memory and CPU low).
    pub fn with_device(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        map: &osp_client::GameMap,
        region: Option<Region>,
    ) -> Result<Self, String> {
        let (chunks, full_map) = match region {
            Some((x, y, w, h)) => {
                let mesh = build_terrain_mesh_region(map, x, y, w, h);
                (vec![Chunk::new(device, &mesh)], false)
            }
            None => {
                let mut chunks = Vec::with_capacity((CHUNKS_PER_AXIS * CHUNKS_PER_AXIS) as usize);
                for cy in 0..CHUNKS_PER_AXIS {
                    for cx in 0..CHUNKS_PER_AXIS {
                        let mesh =
                            build_terrain_mesh_region(map, cx * CHUNK, cy * CHUNK, CHUNK, CHUNK);
                        chunks.push(Chunk::new(device, &mesh));
                    }
                }
                (chunks, true)
            }
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera uniforms"),
            size: 16 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x3,
                    offset: 12,
                    shader_location: 1,
                },
            ],
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terrain pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout)],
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
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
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
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let depth_view = create_depth_view(device, 1, 1);

        Ok(Self {
            pipeline,
            bind_group,
            uniform_buffer,
            chunks,
            full_map,
            depth_view,
            depth_size: (1, 1),
            clear: wgpu::Color {
                r: 0.62,
                g: 0.74,
                b: 0.86,
                a: 1.0,
            },
            overlay: OverlayRenderer::new(device, format),
            models: PlayerModelRenderer::new(device, format),
            effects: EffectRenderer::new(device, format),
            sky: SkyRenderer::new(device, format),
            water: WaterRenderer::new(device, format),
            sky_enabled: true,
            water_enabled: true,
            time: 0.0,
            frame: 0,
        })
    }

    /// Rebuilds the 32×32 chunks touched by `World`'s dirty 16×16×16 chunks.
    pub fn update_dirty_chunks(
        &mut self,
        device: &wgpu::Device,
        map: &osp_client::GameMap,
        dirty: &[(i32, i32, i32)],
    ) {
        if !self.full_map || dirty.is_empty() {
            return;
        }

        let mut targets: HashSet<(i32, i32)> = HashSet::new();
        for &(cx16, cy16, _) in dirty {
            let base_x = (cx16 * 16) / CHUNK;
            let base_y = (cy16 * 16) / CHUNK;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let cx = base_x + dx;
                    let cy = base_y + dy;
                    if (0..CHUNKS_PER_AXIS).contains(&cx) && (0..CHUNKS_PER_AXIS).contains(&cy) {
                        targets.insert((cx, cy));
                    }
                }
            }
        }

        for (cx, cy) in targets {
            let index = (cy * CHUNKS_PER_AXIS + cx) as usize;
            let mesh = build_terrain_mesh_region(map, cx * CHUNK, cy * CHUNK, CHUNK, CHUNK);
            let (vertex_buffer, index_buffer, index_count) = create_buffers(device, &mesh);
            let chunk = &mut self.chunks[index];
            chunk.vertex_buffer = vertex_buffer;
            chunk.index_buffer = index_buffer;
            chunk.index_count = index_count;
        }
    }

    /// Changes the fallback clear color and the sky's horizon color. When the
    /// sky is enabled the horizon color is what the frame starts from.
    pub fn set_clear_color(&mut self, color: [f64; 4]) {
        self.clear = wgpu::Color {
            r: color[0],
            g: color[1],
            b: color[2],
            a: color[3],
        };
        let mut settings = *self.sky.settings();
        settings.horizon_color = [color[0] as f32, color[1] as f32, color[2] as f32];
        self.sky.set_settings(settings);
    }

    /// Replaces the sky colors and sun glow.
    pub fn set_sky_settings(&mut self, settings: SkySettings) {
        self.sky.set_settings(settings);
    }

    pub fn sky_settings(&self) -> &SkySettings {
        self.sky.settings()
    }

    /// Replaces the water settings, rebuilding the plane when its grid or
    /// height changed.
    pub fn set_water_settings(&mut self, device: &wgpu::Device, settings: WaterSettings) {
        self.water.set_settings(device, settings);
    }

    pub fn water_settings(&self) -> &WaterSettings {
        self.water.settings()
    }

    /// Enables or disables the sky pass. With the sky off, the terrain pass
    /// clears the color target to [`Renderer::set_clear_color`]'s color.
    pub fn set_sky_enabled(&mut self, enabled: bool) {
        self.sky_enabled = enabled;
    }

    pub fn sky_enabled(&self) -> bool {
        self.sky_enabled
    }

    /// Enables or disables the water pass.
    pub fn set_water_enabled(&mut self, enabled: bool) {
        self.water_enabled = enabled;
    }

    pub fn water_enabled(&self) -> bool {
        self.water_enabled
    }

    /// Sets the animation clock used by the water shader (seconds). It keeps
    /// advancing by 1/60 s on every encoded frame after this call.
    pub fn set_time(&mut self, seconds: f32) {
        self.time = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
    }

    /// Current animation time in seconds.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Number of frames encoded so far.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Advances the animation clock; called once per encoded frame.
    fn advance_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.time += 1.0 / 60.0;
        if !self.time.is_finite() {
            self.time = 0.0;
        }
    }

    fn ensure_depth(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if (width, height) != self.depth_size {
            self.depth_view = create_depth_view(device, width, height);
            self.depth_size = (width, height);
        }
    }

    /// Access to the 2D overlay pipeline (used to upload HUD bitmaps directly).
    pub fn overlay(&self) -> &OverlayRenderer {
        &self.overlay
    }

    pub fn overlay_mut(&mut self) -> &mut OverlayRenderer {
        &mut self.overlay
    }

    /// Records the full-screen sky pass. It clears the color target, so it
    /// must be the first pass of the frame; the depth buffer is cleared by the
    /// terrain pass that follows.
    pub fn encode_sky(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
    ) {
        self.sky.encode(queue, encoder, view, size, camera);
    }

    /// Records the water pass. Call after the opaque passes (terrain, models,
    /// effects) and before the HUD overlay. The pass tests depth without
    /// writing it, so land and models hide the surface correctly.
    pub fn encode_water(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
    ) {
        if !self.water_enabled {
            return;
        }
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let view_projection = camera.view_projection(aspect);
        self.water.encode(
            queue,
            encoder,
            view,
            &self.depth_view,
            &view_projection,
            [camera.position.x, camera.position.y, camera.position.z],
            self.time,
        );
    }

    /// Records the terrain pass into `encoder`.
    ///
    /// `color_load` selects whether the color target is preserved (`true`, the
    /// sky already drew into it) or cleared to the fallback color (`false`).
    /// The depth buffer is always cleared here, once per frame.
    fn encode_terrain(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        color_load: bool,
    ) {
        self.ensure_depth(device, size.0, size.1);

        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let view_projection = camera.view_projection(aspect);
        queue.write_buffer(
            &self.uniform_buffer,
            0,
            bytemuck::cast_slice(&view_projection.m),
        );

        let color_load_op = if color_load {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(self.clear)
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("terrain pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: color_load_op,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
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
        for chunk in &self.chunks {
            pass.set_vertex_buffer(0, chunk.vertex_buffer.slice(..));
            pass.set_index_buffer(chunk.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..chunk.index_count, 0, 0..1);
        }
    }

    /// Records the sky (when enabled) followed by the terrain. When the sky is
    /// on it already cleared the color target; otherwise the terrain pass
    /// clears it.
    fn encode_sky_and_terrain(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
    ) {
        if self.sky_enabled {
            self.encode_sky(queue, encoder, view, size, camera);
        }
        let color_load = self.sky_enabled;
        self.encode_terrain(device, queue, encoder, view, size, camera, color_load);
    }

    /// Encodes the sky, the terrain and the transparent water into `view`.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain frame"),
        });
        self.advance_frame();
        self.encode_sky_and_terrain(device, queue, &mut encoder, view, size, camera);
        self.encode_water(queue, &mut encoder, view, size, camera);
        encoder.finish()
    }

    /// Encodes the sky, the terrain, the water and an optional HUD overlay
    /// pass.
    ///
    /// `overlay` is a window-sized UI bitmap (`None` keeps the plain 3D frame,
    /// which is what the headless renderer uses).
    pub fn encode_with_overlay(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain + overlay frame"),
        });
        self.advance_frame();
        self.encode_sky_and_terrain(device, queue, &mut encoder, view, size, camera);
        self.encode_water(queue, &mut encoder, view, size, camera);
        if let Some(bitmap) = overlay {
            self.overlay.upload(device, queue, bitmap);
            self.overlay.encode(&mut encoder, view);
        }
        encoder.finish()
    }

    /// Encodes the sky, the terrain, the player models, the first-person
    /// viewmodel, the short-lived effects, the transparent water and, when
    /// `overlay` is given, the 2D HUD into `view`.
    ///
    /// Model passes load the terrain color and depth, so players are correctly
    /// occluded by the world; the viewmodel is drawn afterwards without depth
    /// testing so the local player always sees their gun. Effects are drawn
    /// after the viewmodel with depth testing but no depth writes; the water
    /// plane follows the opaque passes and the HUD goes on top last.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_players(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        players: &[PlayerModel],
        viewmodel: Option<WeaponKind>,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> wgpu::CommandBuffer {
        self.encode_with_players_posed(
            device,
            queue,
            view,
            size,
            camera,
            players,
            viewmodel,
            &ViewmodelPose::default(),
            effects,
            overlay,
        )
    }

    /// Like [`Renderer::encode_with_players_posed`], but also draws the
    /// procedural CTF/TC map objects (intel flags and checkpoints) in the
    /// opaque model pass, after the players and before the viewmodel/effects.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_players_objects(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        players: &[PlayerModel],
        map_objects: &[MapObjectModel],
        viewmodel: Option<WeaponKind>,
        pose: &ViewmodelPose,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain + models + effects + overlay frame"),
        });
        self.advance_frame();
        self.encode_sky_and_terrain(device, queue, &mut encoder, view, size, camera);

        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let view_projection = camera.view_projection(aspect);
        if !players.is_empty() {
            self.models.update_players(device, players);
            self.models.encode(
                queue,
                &mut encoder,
                view,
                &self.depth_view,
                &view_projection,
            );
        }
        if !map_objects.is_empty() {
            self.models.update_map_objects(device, map_objects);
            self.models.encode_map_objects(
                queue,
                &mut encoder,
                view,
                &self.depth_view,
                &view_projection,
            );
        }
        if let Some(kind) = viewmodel {
            self.models.update_viewmodel_posed(device, kind, pose);
            let projection = camera.projection_matrix(aspect);
            self.models
                .encode_viewmodel(queue, &mut encoder, view, &projection);
        }

        self.effects.update(device, queue, effects);
        self.effects.encode(
            queue,
            &mut encoder,
            view,
            &self.depth_view,
            &view_projection,
        );

        // Transparent water goes over the opaque world but under the HUD.
        self.encode_water(queue, &mut encoder, view, size, camera);

        if let Some(bitmap) = overlay {
            self.overlay.upload(device, queue, bitmap);
            self.overlay.encode(&mut encoder, view);
        }
        encoder.finish()
    }

    /// Like [`Renderer::encode_with_players`], but animates the first-person
    /// viewmodel with `pose` (walk bob, mouse sway, recoil, reload, crouch).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_players_posed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        players: &[PlayerModel],
        viewmodel: Option<WeaponKind>,
        pose: &ViewmodelPose,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> wgpu::CommandBuffer {
        self.encode_with_players_objects(
            device,
            queue,
            view,
            size,
            camera,
            players,
            &[],
            viewmodel,
            pose,
            effects,
            overlay,
        )
    }

    pub fn draw(&mut self, gpu: &mut Gpu, camera: &Camera) -> Result<(), String> {
        self.draw_with_overlay(gpu, camera, None)
    }

    /// Draws the terrain and, when `overlay` is given, the 2D HUD on top.
    pub fn draw_with_overlay(
        &mut self,
        gpu: &mut Gpu,
        camera: &Camera,
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> Result<(), String> {
        let Some(frame) = gpu.acquire()? else {
            return Ok(());
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let command =
            self.encode_with_overlay(&gpu.device, &gpu.queue, &view, gpu.size(), camera, overlay);
        gpu.queue.submit(Some(command));
        gpu.present(frame);
        Ok(())
    }

    /// Draws the complete scene: terrain, player models, the local viewmodel,
    /// short-lived effects and the optional HUD. This is the path the
    /// interactive app uses.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_with_players(
        &mut self,
        gpu: &mut Gpu,
        camera: &Camera,
        players: &[PlayerModel],
        viewmodel: Option<WeaponKind>,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> Result<(), String> {
        self.draw_with_players_posed(
            gpu,
            camera,
            players,
            viewmodel,
            &ViewmodelPose::default(),
            effects,
            overlay,
        )
    }

    /// Like [`Renderer::draw_with_players_posed`], but also draws the
    /// procedural CTF/TC map objects.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_with_players_objects(
        &mut self,
        gpu: &mut Gpu,
        camera: &Camera,
        players: &[PlayerModel],
        map_objects: &[MapObjectModel],
        viewmodel: Option<WeaponKind>,
        pose: &ViewmodelPose,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> Result<(), String> {
        let Some(frame) = gpu.acquire()? else {
            return Ok(());
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let command = self.encode_with_players_objects(
            &gpu.device,
            &gpu.queue,
            &view,
            gpu.size(),
            camera,
            players,
            map_objects,
            viewmodel,
            pose,
            effects,
            overlay,
        );
        gpu.queue.submit(Some(command));
        gpu.present(frame);
        Ok(())
    }

    /// Like [`Renderer::draw_with_players`], but animates the local viewmodel
    /// with `pose`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_with_players_posed(
        &mut self,
        gpu: &mut Gpu,
        camera: &Camera,
        players: &[PlayerModel],
        viewmodel: Option<WeaponKind>,
        pose: &ViewmodelPose,
        effects: &[EffectInstance],
        overlay: Option<&osp_core::bitmap::Bitmap>,
    ) -> Result<(), String> {
        self.draw_with_players_objects(gpu, camera, players, &[], viewmodel, pose, effects, overlay)
    }
}

impl Chunk {
    fn new(device: &wgpu::Device, mesh: &TerrainMesh) -> Self {
        let (vertex_buffer, index_buffer, index_count) = create_buffers(device, mesh);
        Self {
            vertex_buffer,
            index_buffer,
            index_count,
        }
    }
}

fn create_buffers(device: &wgpu::Device, mesh: &TerrainMesh) -> (wgpu::Buffer, wgpu::Buffer, u32) {
    // wgpu rejects empty buffers, so a fully-air chunk gets a degenerate
    // triangle that is never visible.
    let (vertices, indices) = if mesh.vertices.is_empty() || mesh.indices.is_empty() {
        (
            vec![TerrainVertex {
                position: [0.0, 0.0, 0.0],
                color: [0.0, 0.0, 0.0],
            }],
            vec![0u32, 0, 0],
        )
    } else {
        (mesh.vertices.clone(), mesh.indices.clone())
    };

    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("terrain chunk vertices"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("terrain chunk indices"),
        contents: bytemuck::cast_slice(&indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    (vertex_buffer, index_buffer, indices.len() as u32)
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
