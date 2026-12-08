//! Full-screen 2D overlay, used for the HUD.
//!
//! `osp-ui` paints the HUD into an [`osp_core::bitmap::Bitmap`]: one `u32` per
//! pixel in RGBA byte order, row-major. This module owns an sRGB texture and a
//! trivial textured pipeline that draws that bitmap over the whole viewport
//! with straight alpha blending and no depth test.
//!
//! The overlay is deliberately independent of the terrain pipeline: its render
//! pass only *loads* the color attachment (the 3D frame is already there), so
//! it can be appended after any number of 3D passes, or skipped entirely.

use osp_core::bitmap::Bitmap;

pub const SHADER: &str = include_str!("overlay.wgsl");

/// Texture format used for UI bitmaps.
pub const OVERLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Packs one RGBA color into the `u32` layout [`Bitmap`] uses: byte order
/// `R, G, B, A` in memory (little-endian `r | g << 8 | b << 16 | a << 24`).
pub const fn pack_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

/// Expands [`Bitmap`] pixels into the row-major RGBA byte stream that
/// `queue.write_texture` expects. Exposed for tests and callers that need a
/// contiguous copy; the renderer itself uploads the `u32` buffer directly.
pub fn rgba_bytes(pixels: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    for &pixel in pixels {
        bytes.extend_from_slice(&pixel.to_le_bytes());
    }
    bytes
}

/// The texture size that fits a bitmap, never zero.
pub fn texture_size(bitmap: &Bitmap) -> (u32, u32) {
    (bitmap.width().max(1) as u32, bitmap.height().max(1) as u32)
}

struct Target {
    texture: wgpu::Texture,
    /// The bind group keeps the texture view alive; only the texture handle is
    /// needed afterwards (for its size).
    bind_group: wgpu::BindGroup,
}

impl Target {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("overlay texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OVERLAY_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            texture,
            bind_group,
        }
    }
}

/// Draws a UI bitmap over the whole viewport.
pub struct OverlayRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target: Target,
}

impl OverlayRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("overlay shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        // The bitmap is uploaded at window resolution and sampled 1:1, so
        // nearest keeps the code-defined font crisp.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("overlay sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay pipeline"),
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
            // The HUD is 2D: it always goes on top and never writes depth.
            depth_stencil: None,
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

        let target = Target::new(device, &bind_group_layout, &sampler, 1, 1);

        Self {
            pipeline,
            bind_group_layout,
            sampler,
            target,
        }
    }

    /// Current overlay texture size. It follows the uploaded bitmap, which the
    /// app normally keeps equal to the window size.
    pub fn size(&self) -> (u32, u32) {
        (self.target.texture.width(), self.target.texture.height())
    }

    /// Recreates the texture and bind group. No-op when the size is unchanged.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == self.size() {
            return;
        }
        self.target = Target::new(
            device,
            &self.bind_group_layout,
            &self.sampler,
            width,
            height,
        );
    }

    /// Uploads a UI bitmap, resizing the texture if the bitmap changed size.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bitmap: &Bitmap) {
        let (width, height) = texture_size(bitmap);
        if (width, height) != self.size() {
            self.resize(device, width, height);
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(bitmap.pixels()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Records the overlay pass into an existing encoder. The pass loads the
    /// color attachment, so it must run after the 3D passes of the frame.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.target.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Encodes the overlay into a fresh command buffer for `view`.
    pub fn draw(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("overlay frame"),
        });
        self.encode(&mut encoder, view);
        encoder.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_rgba_matches_bitmap_byte_order() {
        let packed = pack_rgba(0x11, 0x22, 0x33, 0x44);
        assert_eq!(packed.to_le_bytes(), [0x11, 0x22, 0x33, 0x44]);
        assert_eq!(packed & 0xff, 0x11);
        assert_eq!((packed >> 8) & 0xff, 0x22);
        assert_eq!((packed >> 16) & 0xff, 0x33);
        assert_eq!((packed >> 24) & 0xff, 0x44);
    }

    #[test]
    fn rgba_bytes_is_row_major() {
        let pixels = vec![
            pack_rgba(1, 2, 3, 4),
            pack_rgba(5, 6, 7, 8),
            pack_rgba(9, 10, 11, 12),
        ];
        assert_eq!(
            rgba_bytes(&pixels),
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
        );
    }

    #[test]
    fn texture_size_follows_bitmap_dimensions() {
        let bitmap = Bitmap::new(7, 3).unwrap();
        assert_eq!(texture_size(&bitmap), (7, 3));
        let pixels = rgba_bytes(bitmap.pixels());
        assert_eq!(pixels.len(), 7 * 3 * 4);
        assert!(pixels.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn shader_exposes_both_entry_points() {
        assert!(SHADER.contains("fn vs_main"));
        assert!(SHADER.contains("fn fs_main"));
    }
}
