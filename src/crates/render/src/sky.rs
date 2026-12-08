//! Procedural full-screen sky.
//!
//! The sky is drawn first, as a single full-screen triangle with no vertex
//! buffer: the vertex shader emits three NDC corners that cover the viewport
//! and passes the NDC position to the fragment stage, which reconstructs the
//! view ray from the camera basis. The fragment shader mixes a horizon color
//! into a zenith color and adds a soft glow around a configurable sun
//! direction, so no texture or asset is needed.
//!
//! Colors and the sun are configurable through [`SkySettings`]. The pass clears
//! the color attachment (to the horizon color), so everything drawn later can
//! use `LoadOp::Load`.

use crate::camera::Camera;

pub const SHADER: &str = include_str!("sky.wgsl");

/// Exponent applied to the upward component before mixing horizon and zenith.
/// Below 1 the horizon band is wider, which reads as haze near the ground.
pub const GRADIENT_EXPONENT: f32 = 0.65;

/// Tunable sky appearance. Colors are linear-ish RGB in `0..1` (they are
/// written straight to the color target, like the terrain colors).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkySettings {
    /// Color at and below the horizon line.
    pub horizon_color: [f32; 3],
    /// Color straight up.
    pub zenith_color: [f32; 3],
    /// Color added by the sun glow.
    pub sun_color: [f32; 3],
    /// Direction towards the sun, in world space. Normalized internally.
    pub sun_direction: [f32; 3],
    /// Scale of the sun glow (`0` disables it).
    pub sun_glow: f32,
    /// Angular sharpness of the glow; larger values make a tighter sun.
    pub sun_sharpness: f32,
}

impl Default for SkySettings {
    fn default() -> Self {
        Self {
            horizon_color: [0.62, 0.74, 0.86],
            zenith_color: [0.16, 0.32, 0.62],
            sun_color: [1.0, 0.93, 0.74],
            sun_direction: [0.35, 0.45, 0.82],
            sun_glow: 0.35,
            sun_sharpness: 8.0,
        }
    }
}

impl SkySettings {
    /// A normalized sun direction, falling back to straight up when the
    /// configured direction is zero or not finite.
    pub fn normalized_sun(&self) -> [f32; 3] {
        normalize(self.sun_direction).unwrap_or([0.0, 0.0, 1.0])
    }

    /// The color the color attachment is cleared to before the sky triangle.
    pub fn clear_color(&self) -> [f32; 3] {
        clamp01(self.horizon_color)
    }
}

/// Normalizes `v`, returning `None` for a zero or non-finite vector.
pub fn normalize(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}

fn clamp01(color: [f32; 3]) -> [f32; 3] {
    [
        color[0].clamp(0.0, 1.0),
        color[1].clamp(0.0, 1.0),
        color[2].clamp(0.0, 1.0),
    ]
}

/// CPU mirror of the fragment shader: the sky color seen along `ray`.
///
/// `ray` does not need to be normalized. The result is opaque and clamped to
/// `0..1`; a zero-length ray returns the horizon color instead of panicking.
pub fn sky_color(settings: &SkySettings, ray: [f32; 3]) -> [f32; 4] {
    let Some(dir) = normalize(ray) else {
        return [
            clamp01(settings.horizon_color)[0],
            clamp01(settings.horizon_color)[1],
            clamp01(settings.horizon_color)[2],
            1.0,
        ];
    };

    // Limits on hardware round-off: the shader clamps in the same places.
    let t = dir[2].clamp(0.0, 1.0).powf(GRADIENT_EXPONENT);
    let horizon = clamp01(settings.horizon_color);
    let zenith = clamp01(settings.zenith_color);
    let mut color = [
        horizon[0] + (zenith[0] - horizon[0]) * t,
        horizon[1] + (zenith[1] - horizon[1]) * t,
        horizon[2] + (zenith[2] - horizon[2]) * t,
    ];

    let sun = settings.normalized_sun();
    let facing = (dir[0] * sun[0] + dir[1] * sun[1] + dir[2] * sun[2]).max(0.0);
    let sharpness = settings.sun_sharpness.max(1.0);
    let glow = facing.powf(sharpness) * settings.sun_glow.max(0.0);
    let sun_color = clamp01(settings.sun_color);
    for channel in 0..3 {
        color[channel] = (color[channel] + sun_color[channel] * glow).clamp(0.0, 1.0);
    }

    [color[0], color[1], color[2], 1.0]
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniforms {
    right: [f32; 4],
    up: [f32; 4],
    forward: [f32; 4],
    sun_direction: [f32; 4],
    horizon_color: [f32; 4],
    zenith_color: [f32; 4],
    sun_color: [f32; 4],
    /// `x` = tan(fov/2), `y` = aspect, `z` = glow, `w` = sharpness.
    params: [f32; 4],
}

impl SkyUniforms {
    fn new(settings: &SkySettings, camera: &Camera, aspect: f32) -> Self {
        let right = camera.right();
        let up = camera.up();
        let forward = camera.forward();
        let tan_half_fov = (camera.fov_y * 0.5).tan().max(1e-4);
        let sun = settings.normalized_sun();
        Self {
            right: [right.x, right.y, right.z, 0.0],
            up: [up.x, up.y, up.z, 0.0],
            forward: [forward.x, forward.y, forward.z, 0.0],
            sun_direction: [sun[0], sun[1], sun[2], 0.0],
            horizon_color: color4(settings.horizon_color),
            zenith_color: color4(settings.zenith_color),
            sun_color: color4(settings.sun_color),
            params: [
                tan_half_fov,
                aspect.max(1e-4),
                settings.sun_glow.max(0.0),
                settings.sun_sharpness.max(1.0),
            ],
        }
    }
}

fn color4(color: [f32; 3]) -> [f32; 4] {
    [color[0], color[1], color[2], 1.0]
}

/// GPU resources for the sky pass.
pub struct SkyRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    settings: SkySettings,
}

impl SkyRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_settings(device, format, SkySettings::default())
    }

    pub fn with_settings(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        settings: SkySettings,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky bind group layout"),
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
            label: Some("sky uniforms"),
            size: std::mem::size_of::<SkyUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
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
            // The sky is behind everything: no depth attachment, and the pass
            // runs before the depth buffer is cleared for the world.
            depth_stencil: None,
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

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
            settings,
        }
    }

    pub fn settings(&self) -> &SkySettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: SkySettings) {
        self.settings = settings;
    }

    /// Records the sky pass, clearing the color target to the horizon color.
    ///
    /// The pass has no depth attachment: the depth buffer is cleared by the
    /// first world pass instead. Call this before the terrain pass.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
    ) {
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let uniforms = SkyUniforms::new(&self.settings, camera, aspect);
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let clear = self.settings.clear_color();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sky pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear[0] as f64,
                        g: clear[1] as f64,
                        b: clear[2] as f64,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        // Three vertices, generated from the vertex index: a full-screen
        // triangle with no vertex buffer bound.
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizon_and_zenith_colors_are_matched() {
        let settings = SkySettings {
            sun_glow: 0.0,
            horizon_color: [0.5, 0.6, 0.7],
            zenith_color: [0.1, 0.2, 0.3],
            ..Default::default()
        };
        let horizon = sky_color(&settings, [0.0, 1.0, 0.0]);
        let zenith = sky_color(&settings, [0.0, 0.0, 1.0]);
        assert!((horizon[0] - 0.5).abs() < 1e-5);
        assert!((horizon[2] - 0.7).abs() < 1e-5);
        assert!((zenith[0] - 0.1).abs() < 1e-5);
        assert!((zenith[2] - 0.3).abs() < 1e-5);
        // Both are opaque.
        assert_eq!(horizon[3], 1.0);
        assert_eq!(zenith[3], 1.0);
    }

    #[test]
    fn directions_below_the_horizon_use_the_horizon_color() {
        let settings = SkySettings {
            sun_glow: 0.0,
            ..Default::default()
        };
        let down = sky_color(&settings, [0.0, 0.0, -1.0]);
        let horizon = sky_color(&settings, [1.0, 0.0, 0.0]);
        for channel in 0..3 {
            assert!((down[channel] - horizon[channel]).abs() < 1e-5);
        }
    }

    #[test]
    fn the_sun_glow_brightens_towards_the_sun() {
        let settings = SkySettings {
            sun_direction: [0.0, 0.0, 1.0],
            sun_glow: 0.5,
            sun_sharpness: 4.0,
            ..Default::default()
        };
        let towards_sun = sky_color(&settings, [0.0, 0.0, 1.0]);
        let away = sky_color(&settings, [1.0, 0.0, 0.0]);
        assert!(towards_sun[0] > away[0]);
        assert!(towards_sun[1] > away[1]);
    }

    #[test]
    fn colors_stay_in_range_and_zero_rays_do_not_panic() {
        let settings = SkySettings::default();
        for ray in [
            [0.0, 0.0, 0.0],
            [f32::NAN, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [-1.0, -1.0, -1.0],
            [0.0, 0.0, 1.0],
        ] {
            let color = sky_color(&settings, ray);
            for channel in color {
                assert!(channel.is_finite());
                assert!((0.0..=1.0).contains(&channel));
            }
        }
    }

    #[test]
    fn a_zero_sun_direction_falls_back_to_straight_up() {
        let settings = SkySettings {
            sun_direction: [0.0, 0.0, 0.0],
            ..Default::default()
        };
        assert_eq!(settings.normalized_sun(), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn shader_exposes_both_entry_points() {
        assert!(SHADER.contains("fn vs_main"));
        assert!(SHADER.contains("fn fs_main"));
    }

    #[test]
    fn uniform_layout_is_std430_friendly() {
        // Every member is a vec4 so the Rust struct maps onto the WGSL struct
        // without padding surprises.
        assert_eq!(std::mem::size_of::<SkyUniforms>(), 8 * 16);
        assert_eq!(std::mem::align_of::<SkyUniforms>(), 4);
    }
}
