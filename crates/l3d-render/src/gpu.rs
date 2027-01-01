//! The one GPU device every view shares.

use std::sync::{Arc, Mutex, OnceLock};

/// The wgpu device and queue, opened once for the whole process.
#[derive(Debug)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::AdapterInfo,
    /// The instance the device came from, which also makes the window surfaces a view can draw onto.
    pub instance: wgpu::Instance,
    /// The adapter itself, which says what a surface can show.
    pub(crate) adapter_handle: wgpu::Adapter,
    /// The largest multisample count the view's colour and depth formats both take, up to 4.
    pub(crate) samples: u32,
    /// The last error wgpu reported outside a call that returns one, for the view's status.
    errors: Arc<Mutex<Option<String>>>,
}

static SHARED: OnceLock<Result<Arc<Gpu>, String>> = OnceLock::new();

impl Gpu {
    /// The shared device, opened the first time it is asked for: the best GPU the platform offers, or a software one
    /// where there is none. The reason, when there is no device at all.
    pub fn shared() -> Result<Arc<Self>, String> {
        SHARED.get_or_init(|| Self::open().map(Arc::new)).clone()
    }

    fn open() -> Result<Self, String> {
        // WGPU_BACKEND (vulkan, metal, dx12, gl) picks a backend by hand; otherwise every native backend is tried.
        let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY | wgpu::Backends::GL);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let hardware = pollster::block_on(
            instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }),
        );
        let adapter = match hardware {
            Ok(a) => a,
            Err(first) => {
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { force_fallback_adapter: true, ..Default::default() }))
                    .map_err(|_| format!("there is no GPU to draw the 3D view with ({first})"))?
            }
        };
        let supported = adapter.limits();
        let limits = wgpu::Limits {
            max_buffer_size: supported.max_buffer_size,
            max_texture_dimension_2d: supported.max_texture_dimension_2d,
            ..wgpu::Limits::downlevel_defaults()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Loki 3D"),
            required_limits: limits,
            ..Default::default()
        }))
        .map_err(|e| format!("the GPU would not open for the 3D view: {e}"))?;
        // wgpu's default for an error no call returns is to panic; the view reports it instead.
        let errors = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut last) = sink.lock() {
                *last = Some(e.to_string());
            }
        }));
        let samples = [4, 1]
            .into_iter()
            .find(|&n| {
                [crate::view::COLOR_FORMAT, crate::view::DEPTH_FORMAT]
                    .iter()
                    .all(|f| adapter.get_texture_format_features(*f).flags.sample_count_supported(n))
            })
            .unwrap_or(1);
        Ok(Self { device, queue, adapter: adapter.get_info(), instance, adapter_handle: adapter, samples, errors })
    }

    /// The last error wgpu reported on its own, taken so it is reported once.
    pub fn take_error(&self) -> Option<String> {
        self.errors.lock().ok().and_then(|mut e| e.take())
    }

    /// What draws the view, for the status bar: the adapter and its backend.
    pub fn describe(&self) -> String {
        format!("{} ({:?})", self.adapter.name, self.adapter.backend)
    }
}
