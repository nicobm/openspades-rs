//! Short-lived client effects: bullet tracers, casings, particles, smoke and
//! falling block chunks.
//!
//! The renderer builds one triangle mesh per frame from a list of
//! [`EffectInstance`]s. The instances are deliberately independent of
//! `osp-client`: the app converts its local entities (`Tracer`, `GunCasing`,
//! `Particle`, `Smoke`, `FallingBlock`) into plain positions, sizes and colors,
//! and the pure geometry builder can be tested without a GPU.
//!
//! One dynamic vertex/index buffer is reused across frames and grown on
//! demand. The pipeline uses straight alpha blending and tests depth without
//! writing it, so effects are occluded by the world but do not hide each other.
//!
//! [`EffectInstance::BlockCursor`] is the block-placement preview: a thin
//! outline cube around the target cell plus a translucent highlight on the
//! shared face of the hit block. It goes through the same pass, so it inherits
//! the alpha blend, depth test and missing depth writes described above.

use osp_core::math::Matrix4;

use crate::models::DEPTH_FORMAT;

pub const SHADER: &str = include_str!("effects.wgsl");

/// Quad corners, in cyclic order.
pub const VERTICES_PER_QUAD: usize = 4;
pub const INDICES_PER_QUAD: usize = 6;
/// A tracer is a cross of two thin quads so it is visible from any side.
pub const TRACER_QUADS: usize = 2;
/// A smoke puff is a cross of two vertical quads.
pub const SMOKE_QUADS: usize = 2;
/// Particles are tiny octahedra: visible from every direction without a camera.
pub const SPRITE_VERTICES: usize = 6;
pub const SPRITE_INDICES: usize = 24;
/// A falling block chunk is a box.
pub const BLOCK_FACES: usize = 6;
/// A block cursor is an outline cube made of twelve thin edge boxes plus one
/// quad highlighting the hit face.
pub const CURSOR_EDGES: usize = 12;
/// Quads contributed by the outline cube (one box per edge).
pub const CURSOR_EDGE_QUADS: usize = CURSOR_EDGES * BLOCK_FACES;
/// Quads contributed by the face highlight.
pub const CURSOR_HIGHLIGHT_QUADS: usize = 1;
/// Total quads of a full block cursor.
pub const CURSOR_QUADS: usize = CURSOR_EDGE_QUADS + CURSOR_HIGHLIGHT_QUADS;
/// Half thickness of an outline edge, in world units.
pub const CURSOR_EDGE_HALF_THICKNESS: f32 = 0.012;
/// The outline sits slightly outside the cell to avoid z-fighting with the
/// terrain faces it wraps.
pub const CURSOR_OUTLINE_EXPANSION: f32 = 0.002;
/// Inset of the face highlight so the outline stays visible around it.
pub const CURSOR_FACE_INSET: f32 = 0.06;
/// Offset of the highlight toward the cursor interior, away from the hit block.
pub const CURSOR_FACE_OFFSET: f32 = 0.004;

const IDENTITY_AXES: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// One effect vertex: world-space position and straight-alpha color.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EffectVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

/// Vertex/index data for a batch of effects.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EffectMesh {
    pub vertices: Vec<EffectVertex>,
    pub indices: Vec<u32>,
}

impl EffectMesh {
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() || self.indices.is_empty()
    }
}

/// One effect to draw. Positions are world space; colors are straight RGBA.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EffectInstance {
    /// A bullet streak from `start` to `end`.
    Tracer {
        start: [f32; 3],
        end: [f32; 3],
        width: f32,
        color: [f32; 4],
    },
    /// A small colored sprite (gun casing, debris particle).
    Sprite {
        position: [f32; 3],
        size: f32,
        color: [f32; 4],
    },
    /// A camera-independent smoke puff.
    Smoke {
        position: [f32; 3],
        size: f32,
        color: [f32; 4],
    },
    /// An oriented voxel box (falling block chunk).
    Block {
        center: [f32; 3],
        half_extents: [f32; 3],
        /// Axes of the box in world space (columns of the rotation).
        axes: [[f32; 3]; 3],
        color: [f32; 4],
    },
    /// The block-placement preview: a hollow outline cube around the target
    /// cell (`block`, integer cell coordinates) and a translucent quad on the
    /// face shared with the hit block. `normal` is the hit normal, pointing
    /// from the hit block toward the placement cell.
    BlockCursor {
        block: [i32; 3],
        normal: [i32; 3],
        /// Outline color (usually mostly opaque).
        color: [f32; 4],
        /// Face highlight color (usually much more transparent).
        highlight: [f32; 4],
    },
}

impl EffectInstance {
    /// Approximate number of triangles the instance contributes.
    pub fn triangle_count(&self) -> usize {
        match self {
            EffectInstance::Tracer { .. } | EffectInstance::Smoke { .. } => TRACER_QUADS * 2,
            EffectInstance::Sprite { .. } => SPRITE_INDICES / 3,
            EffectInstance::Block { .. } => BLOCK_FACES * 2,
            EffectInstance::BlockCursor { normal, .. } => {
                let highlight = if normal == &[0, 0, 0] { 0 } else { 1 };
                (CURSOR_EDGE_QUADS + highlight) * 2
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Pure geometry builder
// ---------------------------------------------------------------------------

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: [f32; 3], s: f32) -> [f32; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = length(v);
    if len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn shaded(color: [f32; 4], shade: f32) -> [f32; 4] {
    [
        color[0] * shade,
        color[1] * shade,
        color[2] * shade,
        color[3],
    ]
}

fn push_quad(mesh: &mut EffectMesh, corners: [[f32; 3]; 4], color: [f32; 4]) {
    let base = mesh.vertices.len() as u32;
    for position in corners {
        mesh.vertices.push(EffectVertex { position, color });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn push_tracer(mesh: &mut EffectMesh, start: [f32; 3], end: [f32; 3], width: f32, color: [f32; 4]) {
    let delta = sub(end, start);
    if length(delta) < 1e-6 {
        return;
    }
    let dir = normalize(delta);
    // Pick a reference axis that is not parallel to the streak.
    let reference = if dir[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let side = scale(normalize(cross(dir, reference)), width.max(0.0));
    let up = scale(normalize(cross(dir, side)), width.max(0.0));

    for offset in [side, up] {
        push_quad(
            mesh,
            [
                sub(start, offset),
                sub(end, offset),
                add(end, offset),
                add(start, offset),
            ],
            color,
        );
    }
}

fn push_sprite(mesh: &mut EffectMesh, center: [f32; 3], size: f32, color: [f32; 4]) {
    let s = size.max(0.0);
    // Octahedron: +X, -X, +Y, -Y, +Z, -Z.
    let offsets = [
        [s, 0.0, 0.0],
        [-s, 0.0, 0.0],
        [0.0, s, 0.0],
        [0.0, -s, 0.0],
        [0.0, 0.0, s],
        [0.0, 0.0, -s],
    ];
    let base = mesh.vertices.len() as u32;
    for offset in offsets {
        mesh.vertices.push(EffectVertex {
            position: add(center, offset),
            color,
        });
    }
    // Four faces around the top vertex and four around the bottom vertex.
    mesh.indices.extend_from_slice(&[
        base,
        base + 2,
        base + 4,
        base + 2,
        base + 1,
        base + 4,
        base + 1,
        base + 3,
        base + 4,
        base + 3,
        base,
        base + 4,
        base + 2,
        base,
        base + 5,
        base + 1,
        base + 2,
        base + 5,
        base + 3,
        base + 1,
        base + 5,
        base,
        base + 3,
        base + 5,
    ]);
}

fn push_smoke(mesh: &mut EffectMesh, center: [f32; 3], size: f32, color: [f32; 4]) {
    let s = size.max(0.0);
    let x = [s, 0.0, 0.0];
    let y = [0.0, s, 0.0];
    let z = [0.0, 0.0, s];

    // Vertical XY quad and vertical XZ quad: the two cross at the centre.
    push_quad(
        mesh,
        [
            add(add(center, scale(x, -1.0)), scale(y, -1.0)),
            add(add(center, scale(x, 1.0)), scale(y, -1.0)),
            add(add(center, scale(x, 1.0)), scale(y, 1.0)),
            add(add(center, scale(x, -1.0)), scale(y, 1.0)),
        ],
        color,
    );
    push_quad(
        mesh,
        [
            add(add(center, scale(x, -1.0)), scale(z, -1.0)),
            add(add(center, scale(x, 1.0)), scale(z, -1.0)),
            add(add(center, scale(x, 1.0)), scale(z, 1.0)),
            add(add(center, scale(x, -1.0)), scale(z, 1.0)),
        ],
        color,
    );
}

/// The six cube faces in local `[-1, 1]` space with per-face shading.
const BOX_FACES: [[([f32; 3], f32); 4]; BLOCK_FACES] = [
    // +X
    [
        ([1.0, -1.0, -1.0], 0.78),
        ([1.0, 1.0, -1.0], 0.78),
        ([1.0, 1.0, 1.0], 0.78),
        ([1.0, -1.0, 1.0], 0.78),
    ],
    // -X
    [
        ([-1.0, -1.0, -1.0], 0.68),
        ([-1.0, -1.0, 1.0], 0.68),
        ([-1.0, 1.0, 1.0], 0.68),
        ([-1.0, 1.0, -1.0], 0.68),
    ],
    // +Y
    [
        ([-1.0, 1.0, -1.0], 0.86),
        ([-1.0, 1.0, 1.0], 0.86),
        ([1.0, 1.0, 1.0], 0.86),
        ([1.0, 1.0, -1.0], 0.86),
    ],
    // -Y
    [
        ([-1.0, -1.0, -1.0], 0.62),
        ([1.0, -1.0, -1.0], 0.62),
        ([1.0, -1.0, 1.0], 0.62),
        ([-1.0, -1.0, 1.0], 0.62),
    ],
    // +Z
    [
        ([-1.0, -1.0, 1.0], 1.0),
        ([1.0, -1.0, 1.0], 1.0),
        ([1.0, 1.0, 1.0], 1.0),
        ([-1.0, 1.0, 1.0], 1.0),
    ],
    // -Z
    [
        ([-1.0, -1.0, -1.0], 0.45),
        ([-1.0, 1.0, -1.0], 0.45),
        ([1.0, 1.0, -1.0], 0.45),
        ([1.0, -1.0, -1.0], 0.45),
    ],
];

fn transform_box_corner(
    center: [f32; 3],
    half_extents: [f32; 3],
    axes: [[f32; 3]; 3],
    corner: [f32; 3],
) -> [f32; 3] {
    let mut position = center;
    for axis in 0..3 {
        let component = corner[axis] * half_extents[axis];
        position = add(position, scale(axes[axis], component));
    }
    position
}

fn push_block(
    mesh: &mut EffectMesh,
    center: [f32; 3],
    half_extents: [f32; 3],
    axes: [[f32; 3]; 3],
    color: [f32; 4],
) {
    for face in &BOX_FACES {
        let base = mesh.vertices.len() as u32;
        for (corner, shade) in face {
            mesh.vertices.push(EffectVertex {
                position: transform_box_corner(center, half_extents, axes, *corner),
                color: shaded(color, *shade),
            });
        }
        mesh.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// Appends a block placement cursor: twelve thin boxes forming the outline of
/// the cell `block` and a flat quad on the face shared with the hit block.
///
/// `block` uses integer cell coordinates (the cell spans `block..block + 1`);
/// `normal` is the hit normal that produced the placement cell and may be any
/// non-zero integer axis vector. A zero normal draws only the outline.
fn push_block_cursor(
    mesh: &mut EffectMesh,
    block: [i32; 3],
    normal: [i32; 3],
    color: [f32; 4],
    highlight: [f32; 4],
) {
    let base = [block[0] as f32, block[1] as f32, block[2] as f32];
    let center = [base[0] + 0.5, base[1] + 0.5, base[2] + 0.5];
    let reach = 0.5 + CURSOR_OUTLINE_EXPANSION;

    // Twelve edges: four per axis, running along that axis at the corners of
    // the other two.
    for axis in 0..3 {
        let tangent_a = (axis + 1) % 3;
        let tangent_b = (axis + 2) % 3;
        for sign_a in [-1.0, 1.0] {
            for sign_b in [-1.0, 1.0] {
                let mut half = [CURSOR_EDGE_HALF_THICKNESS; 3];
                half[axis] = reach;
                let mut offset = [0.0; 3];
                offset[tangent_a] = sign_a * reach;
                offset[tangent_b] = sign_b * reach;
                push_block(mesh, add(center, offset), half, IDENTITY_AXES, color);
            }
        }
    }

    // The highlight lies on the face shared with the hit block: the cell face
    // opposite the normal, pushed slightly into the cursor so it wins the depth
    // test against the hit block's face.
    let axis = normal
        .iter()
        .position(|component| *component != 0)
        .unwrap_or(0);
    let sign = normal[axis].signum() as f32;
    if sign != 0.0 {
        let normal_f = {
            let mut n = [0.0; 3];
            n[axis] = sign;
            n
        };
        let face_center = sub(center, scale(normal_f, 0.5 - CURSOR_FACE_OFFSET));
        let u = {
            let mut v = [0.0; 3];
            v[(axis + 1) % 3] = 1.0;
            v
        };
        let v = {
            let mut w = [0.0; 3];
            w[(axis + 2) % 3] = 1.0;
            w
        };
        let half = (0.5 - CURSOR_FACE_INSET).max(0.0);
        let u = scale(u, half);
        let v = scale(v, half);
        push_quad(
            mesh,
            [
                sub(sub(face_center, u), v),
                sub(add(face_center, u), v),
                add(add(face_center, u), v),
                add(sub(face_center, u), v),
            ],
            highlight,
        );
    }
}

/// Default outline color of the block placement cursor.
pub const CURSOR_COLOR: [f32; 4] = [0.45, 0.85, 1.0, 0.85];
/// Default face-highlight color: subtle and heavily transparent.
pub const CURSOR_HIGHLIGHT_COLOR: [f32; 4] = [0.45, 0.85, 1.0, 0.22];

/// Builds the default block cursor instance for a placement cell and hit
/// normal. Returns `None` when `normal` is not a single non-zero axis, which
/// would not describe a placeable face.
pub fn block_cursor(block: [i32; 3], normal: [i32; 3]) -> Option<EffectInstance> {
    let nonzero = normal.iter().filter(|component| **component != 0).count();
    if nonzero != 1 {
        return None;
    }
    Some(EffectInstance::BlockCursor {
        block,
        normal,
        color: CURSOR_COLOR,
        highlight: CURSOR_HIGHLIGHT_COLOR,
    })
}

/// Builds the whole effect mesh for a frame. Empty input yields an empty mesh.
pub fn build_effect_mesh(effects: &[EffectInstance]) -> EffectMesh {
    let mut mesh = EffectMesh::default();
    for effect in effects {
        match effect {
            EffectInstance::Tracer {
                start,
                end,
                width,
                color,
            } => push_tracer(&mut mesh, *start, *end, *width, *color),
            EffectInstance::Sprite {
                position,
                size,
                color,
            } => push_sprite(&mut mesh, *position, *size, *color),
            EffectInstance::Smoke {
                position,
                size,
                color,
            } => push_smoke(&mut mesh, *position, *size, *color),
            EffectInstance::Block {
                center,
                half_extents,
                axes,
                color,
            } => push_block(&mut mesh, *center, *half_extents, *axes, *color),
            EffectInstance::BlockCursor {
                block,
                normal,
                color,
                highlight,
            } => push_block_cursor(&mut mesh, *block, *normal, *color, *highlight),
        }
    }
    mesh
}

/// Extracts orthonormal box axes from a model matrix.
pub fn block_axes(matrix: &Matrix4) -> [[f32; 3]; 3] {
    let x = matrix.get_axis(0);
    let y = matrix.get_axis(1);
    let z = matrix.get_axis(2);
    [
        normalize([x.x, x.y, x.z]),
        normalize([y.x, y.y, y.z]),
        normalize([z.x, z.y, z.z]),
    ]
}

// ---------------------------------------------------------------------------
// GPU renderer
// ---------------------------------------------------------------------------

/// Draws every effect with one dynamic vertex/index buffer.
pub struct EffectRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertex_buffer: Option<wgpu::Buffer>,
    index_buffer: Option<wgpu::Buffer>,
    vertex_capacity: u64,
    index_capacity: u64,
    index_count: u32,
}

impl EffectRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("effects shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effects bind group layout"),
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

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effects camera uniforms"),
            size: 16 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("effects camera bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("effects pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("effects pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<EffectVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 12,
                            shader_location: 1,
                        },
                    ],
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
            // Depth-tested but not depth-written: transparent effects must not
            // hide each other, yet the world still occludes them.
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

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
            vertex_buffer: None,
            index_buffer: None,
            vertex_capacity: 0,
            index_capacity: 0,
            index_count: 0,
        }
    }

    /// Rebuilds the dynamic buffers from `effects`. Empty input records no
    /// draw and leaves the previous buffers allocated for reuse.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        effects: &[EffectInstance],
    ) {
        let mesh = build_effect_mesh(effects);
        if mesh.is_empty() {
            self.index_count = 0;
            return;
        }

        let vertex_bytes = bytemuck::cast_slice(&mesh.vertices);
        let index_bytes = bytemuck::cast_slice(&mesh.indices);

        if self.vertex_buffer.is_none() || vertex_bytes.len() as u64 > self.vertex_capacity {
            let size = (vertex_bytes.len() as u64).next_power_of_two().max(1024);
            self.vertex_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("effects vertices"),
                size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.vertex_capacity = size;
        }
        if self.index_buffer.is_none() || index_bytes.len() as u64 > self.index_capacity {
            let size = (index_bytes.len() as u64).next_power_of_two().max(1024);
            self.index_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("effects indices"),
                size,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.index_capacity = size;
        }

        if let Some(buffer) = self.vertex_buffer.as_ref() {
            queue.write_buffer(buffer, 0, vertex_bytes);
        }
        if let Some(buffer) = self.index_buffer.as_ref() {
            queue.write_buffer(buffer, 0, index_bytes);
        }
        self.index_count = mesh.indices.len() as u32;
    }

    /// Records the effects pass. Call after the player/viewmodel passes and
    /// before the HUD overlay.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        view_projection: &Matrix4,
    ) {
        if self.index_count == 0 {
            return;
        }
        let (Some(vertex_buffer), Some(index_buffer)) =
            (self.vertex_buffer.as_ref(), self.index_buffer.as_ref())
        else {
            return;
        };

        queue.write_buffer(
            &self.uniform_buffer,
            0,
            bytemuck::cast_slice(&view_projection.m),
        );

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("effects pass"),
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
        pass.set_vertex_buffer(0, vertex_buffer.slice(..));
        pass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    fn tracer() -> EffectInstance {
        EffectInstance::Tracer {
            start: [1.0, 2.0, 3.0],
            end: [11.0, 2.0, 3.0],
            width: 0.05,
            color: [1.0, 0.6, 0.2, 1.0],
        }
    }

    #[test]
    fn empty_effect_list_builds_an_empty_mesh() {
        let mesh = build_effect_mesh(&[]);
        assert!(mesh.is_empty());
        assert!(mesh.vertices.is_empty());
        assert!(mesh.indices.is_empty());
    }

    #[test]
    fn tracer_produces_two_quads_and_keeps_its_color() {
        let mesh = build_effect_mesh(&[tracer()]);
        assert_eq!(mesh.vertices.len(), TRACER_QUADS * VERTICES_PER_QUAD);
        assert_eq!(mesh.indices.len(), TRACER_QUADS * INDICES_PER_QUAD);
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.color == [1.0, 0.6, 0.2, 1.0])
        );
        // The streak spans the requested segment.
        let min_x = mesh
            .vertices
            .iter()
            .map(|v| v.position[0])
            .fold(f32::MAX, f32::min);
        let max_x = mesh
            .vertices
            .iter()
            .map(|v| v.position[0])
            .fold(f32::MIN, f32::max);
        assert!(min_x <= 1.0 + 1e-4);
        assert!(max_x >= 11.0 - 1e-4);
    }

    #[test]
    fn zero_length_tracer_builds_nothing() {
        let effect = EffectInstance::Tracer {
            start: [4.0, 4.0, 4.0],
            end: [4.0, 4.0, 4.0],
            width: 0.05,
            color: WHITE,
        };
        assert!(build_effect_mesh(&[effect]).is_empty());
    }

    #[test]
    fn sprite_is_an_octahedron_with_the_requested_color() {
        let effect = EffectInstance::Sprite {
            position: [10.0, 20.0, 30.0],
            size: 0.5,
            color: [0.9, 0.7, 0.2, 0.5],
        };
        let mesh = build_effect_mesh(&[effect]);
        assert_eq!(mesh.vertices.len(), SPRITE_VERTICES);
        assert_eq!(mesh.indices.len(), SPRITE_INDICES);
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.color == [0.9, 0.7, 0.2, 0.5])
        );
        // Every vertex is on one of the six axes around the centre.
        for vertex in &mesh.vertices {
            let dx = (vertex.position[0] - 10.0).abs();
            let dy = (vertex.position[1] - 20.0).abs();
            let dz = (vertex.position[2] - 30.0).abs();
            assert!(
                ((dx - 0.5).abs() < 1e-4) ^ ((dy - 0.5).abs() < 1e-4) ^ ((dz - 0.5).abs() < 1e-4)
            );
        }
    }

    #[test]
    fn smoke_produces_two_quads_and_keeps_alpha() {
        let effect = EffectInstance::Smoke {
            position: [1.0, 2.0, 3.0],
            size: 1.5,
            color: [0.4, 0.4, 0.4, 0.25],
        };
        let mesh = build_effect_mesh(&[effect]);
        assert_eq!(mesh.vertices.len(), SMOKE_QUADS * VERTICES_PER_QUAD);
        assert_eq!(mesh.indices.len(), SMOKE_QUADS * INDICES_PER_QUAD);
        assert!(mesh.vertices.iter().all(|v| v.color[3] == 0.25));
    }

    #[test]
    fn block_produces_six_shaded_faces() {
        let effect = EffectInstance::Block {
            center: [0.0, 0.0, 0.0],
            half_extents: [0.5, 0.5, 0.5],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            color: [0.5, 0.4, 0.3, 1.0],
        };
        let mesh = build_effect_mesh(&[effect]);
        assert_eq!(mesh.vertices.len(), BLOCK_FACES * VERTICES_PER_QUAD);
        assert_eq!(mesh.indices.len(), BLOCK_FACES * INDICES_PER_QUAD);
        // Face shading makes the colors vary; alpha is untouched.
        let shades: Vec<f32> = mesh.vertices.iter().map(|v| v.color[0]).collect();
        assert!(shades.iter().any(|v| (*v - 0.5).abs() < 1e-4));
        assert!(shades.iter().any(|v| (*v - 0.5 * 0.45).abs() < 1e-4));
        assert!(mesh.vertices.iter().all(|v| v.color[3] == 1.0));
    }

    fn cursor() -> EffectInstance {
        block_cursor([10, 20, 30], [0, 0, 1]).expect("axis normal builds a cursor")
    }

    #[test]
    fn block_cursor_builds_outline_and_face_highlight() {
        let mesh = build_effect_mesh(&[cursor()]);
        assert_eq!(mesh.vertices.len(), CURSOR_QUADS * VERTICES_PER_QUAD);
        assert_eq!(mesh.indices.len(), CURSOR_QUADS * INDICES_PER_QUAD);
        assert_eq!(mesh.indices.len() / 3, cursor().triangle_count());

        // The cursor wraps exactly the target cell, with a small margin.
        for axis in 0..3 {
            let min = mesh
                .vertices
                .iter()
                .map(|v| v.position[axis])
                .fold(f32::MAX, f32::min);
            let max = mesh
                .vertices
                .iter()
                .map(|v| v.position[axis])
                .fold(f32::MIN, f32::max);
            let cell = [10.0, 20.0, 30.0][axis];
            assert!(min <= cell + 0.1, "axis {axis} min {min}");
            assert!(max >= cell + 0.9, "axis {axis} max {max}");
            assert!(min >= cell - 0.1, "axis {axis} min {min} leaks out");
            assert!(max <= cell + 1.1, "axis {axis} max {max} leaks out");
        }

        // The last quad is the highlight, on the face shared with the hit
        // block: the -Z face of the cell for a +Z normal.
        let highlight = &mesh.vertices[mesh.vertices.len() - VERTICES_PER_QUAD..];
        for vertex in highlight {
            assert!((vertex.position[2] - 30.0).abs() < 0.01);
            assert!((vertex.color[3] - CURSOR_HIGHLIGHT_COLOR[3]).abs() < 1e-6);
        }
    }

    #[test]
    fn block_cursor_highlight_follows_the_normal() {
        let top = block_cursor([0, 0, 0], [1, 0, 0]).unwrap();
        let mesh = build_effect_mesh(&[top]);
        let highlight = &mesh.vertices[mesh.vertices.len() - VERTICES_PER_QUAD..];
        // A +X normal highlights the -X face of the cell.
        for vertex in highlight {
            assert!((vertex.position[0] - 0.0).abs() < 0.01);
        }
    }

    #[test]
    fn block_cursor_without_a_normal_draws_only_the_outline() {
        let effect = EffectInstance::BlockCursor {
            block: [1, 2, 3],
            normal: [0, 0, 0],
            color: WHITE,
            highlight: WHITE,
        };
        let mesh = build_effect_mesh(&[effect]);
        assert_eq!(mesh.vertices.len(), CURSOR_EDGE_QUADS * VERTICES_PER_QUAD);
        assert_eq!(effect.triangle_count(), CURSOR_EDGE_QUADS * 2);
    }

    #[test]
    fn block_cursor_rejects_non_axis_normals() {
        assert!(block_cursor([0, 0, 0], [0, 0, 0]).is_none());
        assert!(block_cursor([0, 0, 0], [1, 1, 0]).is_none());
        assert!(block_cursor([0, 0, 0], [0, 1, 0]).is_some());
    }

    #[test]
    fn mixed_effects_keep_indices_in_bounds() {
        let effects = [
            tracer(),
            EffectInstance::Sprite {
                position: [0.0; 3],
                size: 0.1,
                color: WHITE,
            },
            EffectInstance::Smoke {
                position: [1.0, 1.0, 1.0],
                size: 1.0,
                color: WHITE,
            },
            EffectInstance::Block {
                center: [2.0, 2.0, 2.0],
                half_extents: [1.0, 1.0, 1.0],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                color: WHITE,
            },
        ];
        let mesh = build_effect_mesh(&effects);
        let limit = mesh.vertices.len() as u32;
        assert!(mesh.indices.iter().all(|index| *index < limit));
        assert_eq!(mesh.indices.len() % 3, 0);
        assert_eq!(
            mesh.vertices.len(),
            TRACER_QUADS * VERTICES_PER_QUAD
                + SPRITE_VERTICES
                + SMOKE_QUADS * VERTICES_PER_QUAD
                + BLOCK_FACES * VERTICES_PER_QUAD
        );
    }

    #[test]
    fn instance_triangle_counts_match_the_builder() {
        let block = EffectInstance::Block {
            center: [0.0; 3],
            half_extents: [1.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            color: WHITE,
        };
        let sprite = EffectInstance::Sprite {
            position: [0.0; 3],
            size: 1.0,
            color: WHITE,
        };
        assert_eq!(tracer().triangle_count(), 4);
        assert_eq!(sprite.triangle_count(), 8);
        assert_eq!(block.triangle_count(), 12);
        assert_eq!(
            build_effect_mesh(&[tracer()]).indices.len() / 3,
            tracer().triangle_count()
        );
    }

    #[test]
    fn block_axes_are_normalized_from_a_matrix() {
        let matrix = Matrix4::rotate(osp_core::math::Vector3::make(0.0, 0.0, 1.0), 0.7);
        let axes = block_axes(&matrix);
        for axis in axes {
            assert!((length(axis) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn shader_exposes_both_entry_points() {
        assert!(SHADER.contains("fn vs_main"));
        assert!(SHADER.contains("fn fs_main"));
    }
}
