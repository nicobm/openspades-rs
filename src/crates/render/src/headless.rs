//! Headless offscreen rendering.
//!
//! Creates a `wgpu` device without a window, renders one frame into a texture
//! and reads the pixels back. Used by `openspades --headless` for automated
//! visual checks on machines where opening a window is undesirable.

use crate::camera::Camera;
use crate::renderer::{Region, Renderer};

pub struct HeadlessImage {
    pub width: u32,
    pub height: u32,
    /// RGBA8, row-major, top-to-bottom.
    pub rgba: Vec<u8>,
}

pub fn render(
    map: &osp_client::GameMap,
    width: u32,
    height: u32,
    camera: &Camera,
    region: Option<Region>,
) -> Result<HeadlessImage, String> {
    let width = width.max(1);
    let height = height.max(1);

    // Vulkan first, then OpenGL through wgpu's GL backend.
    let mut chosen = None;
    let mut last_error = String::new();
    for backends in [wgpu::Backends::VULKAN, wgpu::Backends::GL] {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends;
        let instance = wgpu::Instance::new(descriptor);
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        })) {
            Ok(adapter) => {
                chosen = Some((instance, adapter));
                break;
            }
            Err(err) => {
                last_error = format!("{backends:?}: {err}");
            }
        }
    }
    let (instance, adapter) =
        chosen.ok_or_else(|| format!("no GPU adapter (Vulkan or OpenGL): {last_error}"))?;
    // Keep the instance alive for the whole render.
    let _instance = instance;

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("OpenSpades headless"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .map_err(|e| format!("could not create a GPU device: {e}"))?;

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let mut renderer = Renderer::with_device(&device, format, map, region)?;
    let command = renderer.encode(&device, &queue, &view, (width, height), camera);

    let unpadded_bytes_per_row = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let buffer_size = (padded_bytes_per_row as u64) * (height as u64);

    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("headless readback"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("headless copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );

    queue.submit([command, encoder.finish()]);

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("GPU poll failed: {e}"))?;
    rx.recv()
        .map_err(|_| "readback callback was dropped".to_owned())?
        .map_err(|e| format!("buffer mapping failed: {e}"))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|e| format!("mapped range failed: {e}"))?;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height as usize {
        let start = row * padded_bytes_per_row as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded_bytes_per_row as usize]);
    }
    drop(mapped);
    readback.unmap();

    Ok(HeadlessImage {
        width,
        height,
        rgba,
    })
}
