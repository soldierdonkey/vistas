//! The GPU device and the window surface ([app-shell](../../docs/features/app-shell.md)).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use winit::dpi::PhysicalSize;
use winit::window::Window;

use crate::platform;

#[derive(Debug)]
pub enum GpuError {
    /// No adapter: on the web, the browser has no usable WebGPU.
    NoAdapter(String),
    Surface(String),
    Device(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(e) => write!(f, "no GPU adapter: {e}"),
            Self::Surface(e) => write!(f, "surface: {e}"),
            Self::Device(e) => write!(f, "device: {e}"),
        }
    }
}

pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    /// Kept to make the surface again if it's lost.
    instance: wgpu::Instance,
    window: Arc<Window>,
    /// Set by wgpu's callback, from then on for good.
    lost: Arc<AtomicBool>,
    /// The surface asked to be configured again, once its frame is presented.
    reconfigure: bool,
    config: wgpu::SurfaceConfiguration,
    /// The sRGB format frames are rendered through, so shaders always write
    /// linear colour. On the web the canvas is `Bgra8Unorm` and this is its
    /// `-srgb` view format.
    view_format: wgpu::TextureFormat,
}

/// An instance for `backends`, an adapter (able to present to `surface` if
/// given) and its device. Shared by the window and the headless run.
pub async fn request_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), GpuError> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
    log::info!("adapter: {:?}", adapter.get_info());

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("vistas"),
            // WebGPU's default limits, so the desktop can't drift past what the
            // browser allows; only the texture size follows the adapter.
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(|e| GpuError::Device(e.to_string()))?;
    Ok((adapter, device, queue))
}

pub fn new_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    wgpu::Instance::new(desc)
}

/// A flag that turns true when `device` is lost.
pub fn watch_for_loss(device: &wgpu::Device) -> Arc<AtomicBool> {
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    device.set_device_lost_callback(move |reason, message| {
        log::error!("GPU device lost ({reason:?}): {message}");
        flag.store(true, Ordering::Release);
    });
    lost
}

/// What became of a request for the next frame.
pub enum Acquired {
    Frame(wgpu::SurfaceTexture, wgpu::TextureView),
    /// The window is hidden: stop drawing until it's visible again.
    Occluded,
    /// Skip this frame and try the next.
    Skip,
}

impl GpuContext {
    pub async fn new(window: Arc<Window>, size: PhysicalSize<u32>) -> Result<Self, GpuError> {
        platform::check_gpu().await.map_err(GpuError::NoAdapter)?;
        let instance = new_instance(platform::BACKENDS);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| GpuError::Surface(e.to_string()))?;
        let (adapter, device, queue) = request_device(&instance, Some(&surface)).await?;

        let (width, height) = (size.width.max(1), size.height.max(1));
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| GpuError::Surface("not supported by the adapter".into()))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.remove_srgb_suffix() != *f)
            .unwrap_or(config.format);
        let view_format = format.add_srgb_suffix();
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.alpha_mode = wgpu::CompositeAlphaMode::Auto;
        if view_format != format {
            config.view_formats = vec![view_format];
        }
        surface.configure(&device, &config);
        let lost = watch_for_loss(&device);
        log::info!("surface: {format:?} viewed as {view_format:?}, {width}×{height}");

        Ok(Self {
            device,
            queue,
            surface,
            instance,
            window,
            lost,
            reconfigure: false,
            config,
            view_format,
        })
    }

    pub fn size(&self) -> PhysicalSize<u32> {
        PhysicalSize::new(self.config.width, self.config.height)
    }

    pub fn view_format(&self) -> wgpu::TextureFormat {
        self.view_format
    }

    /// Reconfigure the surface for a new size in physical pixels. Returns
    /// whether the size changed.
    pub fn resize(&mut self, size: PhysicalSize<u32>) -> bool {
        // A window stretched past what the GPU can hold is drawn smaller.
        let largest = self.device.limits().max_texture_dimension_2d;
        let (width, height) = (size.width.clamp(1, largest), size.height.clamp(1, largest));
        if (width, height) == (self.config.width, self.config.height) {
            return false;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        true
    }

    /// The device is gone and everything made with it: nothing more can be
    /// drawn through this context.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// The next frame to draw into, with an sRGB view of it.
    pub fn acquire(&mut self) -> Acquired {
        // Not while a frame is held: wgpu treats that as fatal.
        if std::mem::take(&mut self.reconfigure) {
            self.surface.configure(&self.device, &self.config);
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.reconfigure = true;
                frame
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.reconfigure = true;
                return Acquired::Skip;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                match self.instance.create_surface(self.window.clone()) {
                    Ok(surface) => {
                        self.surface = surface;
                        self.reconfigure = true;
                    }
                    Err(e) => log::warn!("surface lost, and not made again: {e}"),
                }
                return Acquired::Skip;
            }
            wgpu::CurrentSurfaceTexture::Occluded => return Acquired::Occluded,
            other => {
                log::debug!("skipping frame: {other:?}");
                return Acquired::Skip;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.view_format),
            ..Default::default()
        });
        Acquired::Frame(frame, view)
    }

    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.queue.present(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destroyed_device_is_reported_lost() {
        let instance = new_instance(platform::BACKENDS);
        // The queue has to stay alive: the loss is reported once it has emptied.
        let (device, _queue) = match pollster::block_on(request_device(&instance, None)) {
            Ok((_, device, queue)) => (device, queue),
            Err(GpuError::NoAdapter(e)) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let lost = watch_for_loss(&device);
        assert!(!lost.load(Ordering::Acquire));
        device.destroy();
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(lost.load(Ordering::Acquire));
    }
}
