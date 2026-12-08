//! wgpu device and swapchain management.
//!
//! `wgpu` is a pure-Rust API. On Linux it uses the system **Vulkan** driver
//! (the same way the C++ client used the system OpenGL driver); no C or C++
//! source is part of the game.

use std::sync::Arc;

use winit::window::Window;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub info: wgpu::AdapterInfo,
    size: (u32, u32),
}

impl Gpu {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        // Vulkan first, then wgpu's OpenGL backend. Each backend needs its own
        // instance, and the surface is created from that instance.
        let mut last_error = String::new();

        for backends in [wgpu::Backends::VULKAN, wgpu::Backends::GL] {
            let instance = create_instance(backends);
            let surface = match instance.create_surface(window.clone()) {
                Ok(surface) => surface,
                Err(err) => {
                    last_error = format!("{backends:?}: could not create a surface: {err}");
                    continue;
                }
            };

            let adapter = match pollster::block_on(instance.request_adapter(
                &wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    force_fallback_adapter: false,
                    compatible_surface: Some(&surface),
                    apply_limit_buckets: false,
                },
            )) {
                Ok(adapter) => adapter,
                Err(err) => {
                    last_error = format!("{backends:?}: no suitable adapter: {err}");
                    continue;
                }
            };

            let (device, queue) =
                match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: Some("OpenSpades"),
                    required_features: wgpu::Features::empty(),
                    required_limits: adapter.limits(),
                    ..Default::default()
                })) {
                    Ok(device) => device,
                    Err(err) => {
                        last_error = format!("{backends:?}: could not create a device: {err}");
                        continue;
                    }
                };

            let size = window.inner_size();
            let width = size.width.max(1);
            let height = size.height.max(1);
            let mut config = match surface.get_default_config(&adapter, width, height) {
                Some(config) => config,
                None => {
                    last_error = format!("{backends:?}: the surface has no supported configuration");
                    continue;
                }
            };
            config.present_mode = wgpu::PresentMode::AutoVsync;
            config.desired_maximum_frame_latency = 2;
            surface.configure(&device, &config);

            let info = adapter.get_info();

            return Ok(Self {
                instance,
                adapter,
                device,
                queue,
                surface,
                config,
                info,
                size: (width, height),
            });
        }

        Err(format!(
            "no GPU adapter was found with Vulkan or OpenGL: {last_error}"
        ))
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == self.size {
            return;
        }
        self.size = (width, height);
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.size.0 as f32 / self.size.1 as f32
    }

    /// Acquires the next frame texture. `None` means the frame should be
    /// skipped (occluded, timed out, or the surface was just reconfigured).
    pub fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>, String> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Ok(Some(frame)),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.surface.configure(&self.device, &self.config);
                Ok(Some(frame))
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Timeout => Ok(None),
            wgpu::CurrentSurfaceTexture::Occluded => Ok(None),
            wgpu::CurrentSurfaceTexture::Validation => {
                Err("surface validation error".to_owned())
            }
        }
    }

    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.queue.present(frame);
    }

    /// Acquires the next frame, clears it to `color`, and presents it.
    pub fn clear_frame(&mut self, color: [f64; 4]) -> Result<(), String> {
        let Some(frame) = self.acquire()? else {
            return Ok(());
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: color[0],
                            g: color[1],
                            b: color[2],
                            a: color[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        Ok(())
    }
}

fn create_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = backends;
    wgpu::Instance::new(descriptor)
}
