//! The 3D views a session shows: their cameras, the gestures that move them, and their frames.
//!
//! A view is attached through `viewport.attach` like any other method, and answers an id. The front end then draws
//! from a render thread with [`frame`] and sends pointer input with [`input`], both by that id and without going
//! through the session, so a slow frame never holds up a command and a command never holds up input.
//!
//! Gestures live here, not in the front ends, so every platform moves the camera the same way:
//!
//! * Mouse: drag to orbit; Shift-drag or the middle button to pan; Ctrl-drag or the right button to dolly; the
//!   wheel dollies.
//! * Touch: one finger orbits; two fingers pan and pinch. A touch is ignored while a pen is on or near the screen, and
//!   for half a second after, so a resting palm doesn't move the view.
//! * Pen: orbits like a mouse, or draws pressure and tilt test strokes when the pen test is on (`view.penTest`).
//!
//! A view draws only when something changed: [`frame`] answers `None` otherwise.
//!
//! Where the platform hands over a window surface (Android's `SurfaceView`), [`attach_surface`] gives it to the view,
//! which then draws straight onto it with [`present`] instead of handing pixels back through [`frame`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Instant;

use l3d_render::{Frame, Gpu, Image, OrbitCamera, Overlay, RenderScene, StrokePoint, Style, ViewRenderer, ViewSurface, wgpu};
use serde_json::{Value, json};

use crate::input::{self, Device, InputSample, Phase};

/// Samples a view holds between frames. A front end that stops drawing loses the oldest, not the app's memory.
const MAX_PENDING: usize = 8192;
/// How long after a pen was last seen that touches are still taken for a palm.
const PALM_NS: u64 = 500_000_000;
/// How fast a dolly drag moves the camera: the distance changes by a factor of e for each 200 points dragged.
const DOLLY_PER_POINT: f32 = 0.005;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn registry() -> &'static Mutex<HashMap<u64, Weak<ViewportShared>>> {
    static VIEWS: OnceLock<Mutex<HashMap<u64, Weak<ViewportShared>>>> = OnceLock::new();
    VIEWS.get_or_init(Default::default)
}

fn lookup(id: u64) -> Result<Arc<ViewportShared>, String> {
    lock(registry()).get(&id).and_then(Weak::upgrade).ok_or_else(|| format!("there is no 3D view {id}"))
}

/// Draws view `id` if anything changed since its last frame. `Ok(None)` when nothing did.
pub fn frame(id: u64) -> Result<Option<Image>, String> {
    lookup(id)?.frame()
}

/// Draws view `id` onto its window surface if anything changed. `Ok(None)` when the view has no surface (then the
/// front end uses [`frame`]); `Ok(Some(false))` when nothing changed, or the window took no frame this time.
pub fn present(id: u64) -> Result<Option<bool>, String> {
    lookup(id)?.with(ViewState::present)
}

/// Gives view `id` a window surface, made on [`Gpu::instance`], to draw onto from now on. The surface is dropped, and
/// the reason answered, when the GPU can't draw on it; the view then goes on handing back frames.
pub fn attach_surface(id: u64, surface: wgpu::Surface<'static>) -> Result<(), String> {
    let view = lookup(id)?;
    let gpu = Gpu::shared().map_err(|e| format!("the 3D view can't draw: {e}"))?;
    let surface = ViewSurface::new(gpu, surface)?;
    view.with(|state| {
        state.surface = Some(surface);
        state.dirty = true;
    });
    Ok(())
}

/// Takes view `id`'s window surface away, for the platform to drop before it lets the window go. `None` when the view
/// had none, or is gone (its surface went with it).
pub fn detach_surface(id: u64) -> Option<ViewSurface> {
    let view = lookup(id).ok()?;
    view.with(|state| {
        state.dirty = true;
        state.surface.take()
    })
}

/// Queues packed input samples (see [`crate::input`]) for view `id`; the next frame applies them.
pub fn input(id: u64, bytes: &[u8]) -> Result<(), String> {
    let view = lookup(id)?;
    let samples = InputSample::parse_all(bytes)?;
    let mut pending = lock(&view.pending);
    pending.extend(samples);
    let over = pending.len().saturating_sub(MAX_PENDING);
    pending.drain(..over);
    Ok(())
}

/// A view, shared between the session that owns it and the front end's render thread.
#[derive(Debug)]
pub struct ViewportShared {
    pub(crate) id: u64,
    pending: Mutex<Vec<InputSample>>,
    state: Mutex<ViewState>,
}

impl ViewportShared {
    pub(crate) fn attach(width: u32, height: u32, scale: f32, style: Style, scene: Arc<RenderScene>) -> Result<Arc<Self>, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut state = ViewState::new(style, scene);
        state.resize(width, height, scale)?;
        let view = Arc::new(Self { id, pending: Mutex::new(Vec::new()), state: Mutex::new(state) });
        lock(registry()).insert(id, Arc::downgrade(&view));
        Ok(view)
    }

    pub(crate) fn detach(&self) {
        lock(registry()).remove(&self.id);
    }

    /// Applies queued input, then runs `f` on the view.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut ViewState) -> R) -> R {
        let samples = std::mem::take(&mut *lock(&self.pending));
        let mut state = lock(&self.state);
        for s in &samples {
            state.apply(s);
        }
        f(&mut state)
    }

    fn frame(&self) -> Result<Option<Image>, String> {
        self.with(ViewState::frame)
    }
}

/// One pointer that is down.
#[derive(Clone, Copy, Debug)]
struct Pointer {
    device: Device,
    x: f32,
    y: f32,
    buttons: u32,
}

/// The last pen reading, for the status bar.
#[derive(Clone, Copy, Debug, Default)]
struct PenReading {
    seen: bool,
    pressure: f32,
    tilt_x: f32,
    tilt_y: f32,
    last_ns: u64,
    /// Samples a second, smoothed.
    rate_hz: f32,
}

/// What a view holds between frames.
#[derive(Debug)]
pub struct ViewState {
    width: u32,
    height: u32,
    scale: f32,
    pub(crate) camera: OrbitCamera,
    scene: Arc<RenderScene>,
    style: Style,
    pub(crate) pen_test: bool,
    strokes: Vec<Vec<StrokePoint>>,
    drawing: Option<u32>,
    pointers: HashMap<u32, Pointer>,
    pen: PenReading,
    pen_down: bool,
    dirty: bool,
    frames: u64,
    frame_ms: f32,
    error: Option<String>,
    renderer: Option<ViewRenderer>,
    /// The window surface the view draws onto, where the platform gave one.
    surface: Option<ViewSurface>,
}

impl ViewState {
    fn new(style: Style, scene: Arc<RenderScene>) -> Self {
        Self {
            width: 1,
            height: 1,
            scale: 1.0,
            camera: OrbitCamera::default(),
            scene,
            style,
            pen_test: false,
            strokes: Vec::new(),
            drawing: None,
            pointers: HashMap::new(),
            pen: PenReading::default(),
            pen_down: false,
            dirty: true,
            frames: 0,
            frame_ms: 0.0,
            error: None,
            renderer: None,
            surface: None,
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32, scale: f32) -> Result<(), String> {
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(format!("a 3D view can't be {width} × {height} pixels"));
        }
        if !(scale.is_finite() && scale > 0.0) {
            return Err(format!("a 3D view's scale must be a positive number, not {scale}"));
        }
        (self.width, self.height, self.scale) = (width, height, scale);
        self.dirty = true;
        Ok(())
    }

    pub(crate) fn set_scene(&mut self, scene: Arc<RenderScene>) {
        self.scene = scene;
        self.dirty = true;
    }

    pub(crate) fn set_style(&mut self, style: Style) {
        self.style = style;
        self.dirty = true;
    }

    pub(crate) fn changed(&mut self) {
        self.dirty = true;
    }

    /// Slides the camera by `x`, `y` points across the view.
    pub(crate) fn pan_points(&mut self, x: f32, y: f32) {
        self.camera.pan(x * self.scale, y * self.scale, self.height as f32);
        self.dirty = true;
    }

    pub(crate) fn clear_strokes(&mut self) {
        self.strokes.clear();
        self.drawing = None;
        self.dirty = true;
    }

    pub(crate) fn frame_all(&mut self) {
        if let Some((centre, radius)) = self.scene.bounds() {
            self.camera.frame(centre, radius, self.aspect());
        } else {
            self.camera = OrbitCamera::default();
        }
        self.dirty = true;
    }

    fn aspect(&self) -> f32 {
        self.width as f32 / self.height as f32
    }

    fn frame(&mut self) -> Result<Option<Image>, String> {
        // A view with a surface draws with `present`; reading it back too would take its frames away from the window.
        if !self.dirty || self.surface.is_some() {
            return Ok(None);
        }
        self.dirty = false;
        let started = Instant::now();
        let result = self.draw();
        match &result {
            Ok(_) => {
                self.frames += 1;
                self.frame_ms = started.elapsed().as_secs_f32() * 1000.0;
                self.error = None;
            }
            Err(e) => self.error = Some(e.clone()),
        }
        result.map(Some)
    }

    fn draw(&mut self) -> Result<Image, String> {
        let renderer = match &mut self.renderer {
            Some(r) => r,
            None => self.renderer.insert(ViewRenderer::new(Gpu::shared().map_err(|e| format!("the 3D view can't draw: {e}"))?)),
        };
        let overlay = Overlay { strokes: &self.strokes, scale: self.scale };
        renderer.render(self.width, self.height, &self.scene, &self.camera, &self.style, &overlay)
    }

    fn present(&mut self) -> Result<Option<bool>, String> {
        let Some(surface) = self.surface.as_mut() else { return Ok(None) };
        if !self.dirty {
            return Ok(Some(false));
        }
        // Includes waiting for the window to free a buffer, which with vsync can be up to a display refresh.
        let started = Instant::now();
        let renderer = match &mut self.renderer {
            Some(r) => r,
            None => self.renderer.insert(ViewRenderer::new(Gpu::shared().map_err(|e| format!("the 3D view can't draw: {e}"))?)),
        };
        let overlay = Overlay { strokes: &self.strokes, scale: self.scale };
        let frame = Frame { width: self.width, height: self.height, scene: &self.scene, camera: &self.camera, style: &self.style, overlay: &overlay };
        match renderer.present(surface, &frame) {
            Ok(drew) => {
                if drew {
                    self.dirty = false;
                    self.frames += 1;
                    self.frame_ms = started.elapsed().as_secs_f32() * 1000.0;
                    self.error = None;
                }
                Ok(Some(drew))
            }
            Err(e) => {
                self.dirty = false;
                self.error = Some(e.clone());
                Err(e)
            }
        }
    }

    pub(crate) fn stats(&self) -> Value {
        let gpu = self.renderer.as_ref().map(|r| r.gpu().describe());
        json!({
            "width": self.width,
            "height": self.height,
            "frames": self.frames,
            "frame_ms": self.frame_ms,
            "triangles": self.scene.triangle_count(),
            "gpu": gpu,
            "error": self.error,
            "surface": self.surface.is_some(),
            "pen_test": self.pen_test,
            "strokes": self.strokes.len(),
            "pen": {
                "seen": self.pen.seen,
                "pressure": self.pen.pressure,
                "tilt_x": self.pen.tilt_x,
                "tilt_y": self.pen.tilt_y,
                "rate_hz": self.pen.rate_hz,
            },
        })
    }

    pub(crate) fn camera_json(&self) -> Value {
        let c = &self.camera;
        json!({
            "target": c.target.to_array(),
            "distance": c.distance,
            "yaw": c.yaw.to_degrees(),
            "pitch": c.pitch.to_degrees(),
            "eye": c.eye().to_array(),
        })
    }

    /// Applies one input sample.
    fn apply(&mut self, s: &InputSample) {
        if s.flags & input::PREDICTED != 0 {
            return;
        }
        match s.device {
            Device::Pen | Device::Eraser => self.pen_sample(s),
            Device::Touch => self.touch_sample(s),
            Device::Mouse => self.mouse_sample(s),
        }
    }

    fn pen_sample(&mut self, s: &InputSample) {
        let p = &mut self.pen;
        if p.seen && s.time_ns > p.last_ns {
            let hz = 1e9 / (s.time_ns - p.last_ns) as f32;
            p.rate_hz = if p.rate_hz > 0.0 { p.rate_hz * 0.9 + hz * 0.1 } else { hz };
        }
        (p.seen, p.pressure, p.tilt_x, p.tilt_y, p.last_ns) = (true, s.pressure, s.tilt_x, s.tilt_y, s.time_ns);
        // Palms near a pen don't count as fingers, so any finger already down is let go.
        self.pointers.retain(|_, ptr| ptr.device != Device::Touch);
        match s.phase {
            Phase::Down => self.pen_down = true,
            Phase::Up | Phase::Cancel => self.pen_down = false,
            _ => {}
        }
        if self.pen_test {
            self.draw_stroke(s);
        } else if s.phase == Phase::Scroll {
            self.scroll(s);
        } else {
            let buttons = if s.buttons & input::BARREL != 0 { input::MIDDLE } else { input::PRIMARY };
            self.drag(s, buttons);
        }
        self.dirty = true;
    }

    fn draw_stroke(&mut self, s: &InputSample) {
        let point = StrokePoint { x: s.x, y: s.y, pressure: s.pressure, tilt: Some((s.tilt_x, s.tilt_y)) };
        match s.phase {
            Phase::Down => {
                self.strokes.push(vec![point]);
                self.drawing = Some(s.pointer);
            }
            Phase::Move if self.drawing == Some(s.pointer) => {
                if let Some(stroke) = self.strokes.last_mut() {
                    stroke.push(point);
                }
            }
            Phase::Up if self.drawing == Some(s.pointer) => {
                if let Some(stroke) = self.strokes.last_mut() {
                    stroke.push(point);
                }
                self.drawing = None;
            }
            Phase::Cancel if self.drawing == Some(s.pointer) => {
                self.strokes.pop();
                self.drawing = None;
            }
            _ => {}
        }
    }

    fn touch_sample(&mut self, s: &InputSample) {
        let pen_near = self.pen_down || (self.pen.seen && s.time_ns.saturating_sub(self.pen.last_ns) < PALM_NS);
        if pen_near {
            self.pointers.retain(|_, p| p.device != Device::Touch);
            return;
        }
        match s.phase {
            Phase::Down => {
                self.pointers.insert(s.pointer, Pointer { device: Device::Touch, x: s.x, y: s.y, buttons: input::PRIMARY });
            }
            Phase::Move => self.touch_move(s),
            Phase::Up | Phase::Cancel => {
                self.pointers.remove(&s.pointer);
            }
            _ => {}
        }
    }

    fn touch_move(&mut self, s: &InputSample) {
        let touches: Vec<(u32, Pointer)> = self.pointers.iter().filter(|(_, p)| p.device == Device::Touch).map(|(k, p)| (*k, *p)).collect();
        let Some(me) = touches.iter().find(|(k, _)| *k == s.pointer).map(|(_, p)| *p) else { return };
        match touches.len() {
            1 => self.camera.orbit((s.x - me.x) / self.scale, (s.y - me.y) / self.scale),
            n if n >= 2 => {
                let Some((_, other)) = touches.iter().find(|(k, _)| *k != s.pointer) else { return };
                let before = glam_len(me.x - other.x, me.y - other.y);
                let after = glam_len(s.x - other.x, s.y - other.y);
                self.camera.pan((s.x - me.x) * 0.5, (s.y - me.y) * 0.5, self.height as f32);
                if before > 1.0 && after > 1.0 {
                    self.camera.dolly(before / after);
                }
            }
            _ => {}
        }
        if let Some(p) = self.pointers.get_mut(&s.pointer) {
            (p.x, p.y) = (s.x, s.y);
        }
        self.dirty = true;
    }

    fn mouse_sample(&mut self, s: &InputSample) {
        if s.phase == Phase::Scroll {
            self.scroll(s);
        } else {
            self.drag(s, s.buttons);
        }
    }

    fn scroll(&mut self, s: &InputSample) {
        if s.scroll_y != 0.0 {
            self.camera.dolly(1.1f32.powf(s.scroll_y.clamp(-20.0, 20.0)));
            self.dirty = true;
        }
    }

    /// A mouse-like drag: orbit, pan or dolly by the buttons and keys held.
    fn drag(&mut self, s: &InputSample, buttons: u32) {
        match s.phase {
            Phase::Down => {
                self.pointers.insert(s.pointer, Pointer { device: s.device, x: s.x, y: s.y, buttons });
            }
            Phase::Move => {
                let Some(p) = self.pointers.get_mut(&s.pointer) else { return };
                let (dx, dy) = ((s.x - p.x) / self.scale, (s.y - p.y) / self.scale);
                (p.x, p.y) = (s.x, s.y);
                let held = p.buttons | buttons;
                let shift = s.flags & input::SHIFT != 0;
                let ctrl = s.flags & input::CTRL != 0;
                if held & input::MIDDLE != 0 || (held & input::PRIMARY != 0 && shift) {
                    self.camera.pan(dx * self.scale, dy * self.scale, self.height as f32);
                } else if held & input::SECONDARY != 0 || (held & input::PRIMARY != 0 && ctrl) {
                    self.camera.dolly((dy * DOLLY_PER_POINT).exp());
                } else if held & input::PRIMARY != 0 {
                    self.camera.orbit(dx, dy);
                } else {
                    return;
                }
                self.dirty = true;
            }
            Phase::Up | Phase::Cancel => {
                self.pointers.remove(&s.pointer);
            }
            _ => {}
        }
    }
}

fn glam_len(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}
