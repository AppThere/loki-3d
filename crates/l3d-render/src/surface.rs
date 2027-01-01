//! A window surface that a view draws straight onto, where the platform hands one over (Android's `SurfaceView`),
//! instead of reading its pixels back.

use std::sync::Arc;

use crate::Gpu;
use crate::view::COLOR_FORMAT;

/// A window surface, set up for one view. Made from a [`wgpu::Surface`] that the platform layer created on
/// [`Gpu::instance`]; dropping it lets the window go.
pub struct ViewSurface {
    gpu: Arc<Gpu>,
    surface: wgpu::Surface<'static>,
    /// The format the surface is configured with: the view's sRGB format, or its linear twin viewed as sRGB.
    format: wgpu::TextureFormat,
    view_formats: Vec<wgpu::TextureFormat>,
    alpha_mode: wgpu::CompositeAlphaMode,
    /// The size the surface is configured for; (0, 0) until the first frame, or when it must be set up again.
    configured: (u32, u32),
}

impl std::fmt::Debug for ViewSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewSurface").field("format", &self.format).field("configured", &self.configured).finish_non_exhaustive()
    }
}

impl ViewSurface {
    /// Sets up `surface` for drawing a view on `gpu`, or says why the GPU can't draw on it (then the view reads its
    /// pixels back instead).
    pub fn new(gpu: Arc<Gpu>, surface: wgpu::Surface<'static>) -> Result<Self, String> {
        let caps = surface.get_capabilities(&gpu.adapter_handle);
        if caps.formats.is_empty() {
            return Err("the GPU can't draw on this window".to_owned());
        }
        let linear = COLOR_FORMAT.remove_srgb_suffix();
        let reinterprets = gpu.adapter_handle.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
        let (format, view_formats) = if caps.formats.contains(&COLOR_FORMAT) {
            (COLOR_FORMAT, Vec::new())
        } else if reinterprets && caps.formats.contains(&linear) {
            (linear, vec![COLOR_FORMAT])
        } else {
            return Err(format!("the window offers no colour format the 3D view draws in (it offers {:?})", caps.formats));
        };
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        Ok(Self { gpu, surface, format, view_formats, alpha_mode, configured: (0, 0) })
    }

    fn configure(&mut self, width: u32, height: u32) {
        self.surface.configure(
            &self.gpu.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: self.format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: 2,
                alpha_mode: self.alpha_mode,
                view_formats: self.view_formats.clone(),
            },
        );
        self.configured = (width, height);
    }

    /// The next texture to draw on, at `width` × `height`. `None` when the window can't take a frame now (it is
    /// hidden, or changing); the view tries again next frame.
    pub(crate) fn acquire(&mut self, width: u32, height: u32) -> Result<Option<wgpu::SurfaceTexture>, String> {
        if self.configured != (width, height) {
            self.configure(width, height);
        }
        for attempt in 0..2 {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) => return Ok(Some(t)),
                wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                    // Drawn on as it is, and set up again before the next frame.
                    self.configured = (0, 0);
                    return Ok(Some(t));
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return Ok(None),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost if attempt == 0 => self.configure(width, height),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => return Ok(None),
                wgpu::CurrentSurfaceTexture::Validation => {
                    let detail = self.gpu.take_error().unwrap_or_default();
                    return Err(format!("the window refused a frame of the 3D view: {detail}"));
                }
            }
        }
        Ok(None)
    }
}
