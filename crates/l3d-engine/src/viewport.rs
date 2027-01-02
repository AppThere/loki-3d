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
//! * A click (the primary button, a tap or a pen tap that goes down and up without moving) picks what is under it;
//!   with Shift it adds to the selection. The view works out what was hit there and then, with the camera as it was,
//!   and keeps it for the session, which owns the selection and takes it at the start of its next call. In Edit mode
//!   it picks a vertex, edge or face of the edited mesh instead; one hidden behind a surface can't be picked unless
//!   the view draws no faces or see-through ones.
//! * With the move, turn or scale tool (`view.tool`), the active object shows handles. A drag that starts on one, by
//!   mouse, finger or pen, changes the selection instead of the camera: the view shows the change as it goes, and on
//!   release keeps it for the session, which makes it with the `object.move`, `object.rotate` or `object.scale`
//!   command, one undo step for the whole drag. A drag that misses the handles moves the camera as before.
//! * Each view has its own shading (`view.shading`): solid faces, a wireframe, faces with their edges, or see-through.
//!
//! A view draws only when something changed: [`frame`] answers `None` otherwise.
//!
//! Where the platform hands over a window surface (Android's `SurfaceView`), [`attach_surface`] gives it to the view,
//! which then draws straight onto it with [`present`] instead of handing pixels back through [`frame`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Instant;

use l3d_core::Vec2;
use l3d_mesh::Element;
use l3d_render::{
    Edit, Frame, Gizmo, Gpu, Handle, Image, OrbitCamera, Overlay, RenderScene, Screen, Shading, StrokePoint, Style, Tool, ViewRenderer, ViewSurface,
    wgpu,
};
use serde_json::{Value, json};

use crate::input::{self, Device, InputSample, Phase};

/// Samples a view holds between frames. A front end that stops drawing loses the oldest, not the app's memory.
const MAX_PENDING: usize = 8192;
/// How long after a pen was last seen that touches are still taken for a palm.
const PALM_NS: u64 = 500_000_000;
/// How fast a dolly drag moves the camera: the distance changes by a factor of e for each 200 points dragged.
const DOLLY_PER_POINT: f32 = 0.005;
/// How far, in points, a pointer may wander between going down and up and still count as a click.
const CLICK_SLOP: f32 = 6.0;
/// How near, in points, a click must fall to an empty's cross to pick it.
const PICK_REACH: f32 = 8.0;
/// Clicks and handle drags a view keeps for the session; a session that stops calling loses the newest.
const MAX_ACTIONS: usize = 32;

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
    /// Where it went down.
    start_x: f32,
    start_y: f32,
    /// Whether it has wandered past [`CLICK_SLOP`], or shared a gesture with another finger, so it is no click.
    moved: bool,
}

impl Pointer {
    fn down(device: Device, s: &InputSample, buttons: u32) -> Self {
        Self { device, x: s.x, y: s.y, buttons, start_x: s.x, start_y: s.y, moved: false }
    }

    /// Notes a move to `x`, `y`, at `scale` pixels a point.
    fn track(&mut self, x: f32, y: f32, scale: f32) {
        (self.x, self.y) = (x, y);
        if glam_len(x - self.start_x, y - self.start_y) > CLICK_SLOP * scale {
            self.moved = true;
        }
    }
}

/// What a click in the view picked, for the session to select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    /// The object under the click, as the engine names it; `None` for empty space.
    pub(crate) id: Option<u64>,
    /// Shift was held: add to the selection rather than replace it.
    pub(crate) extend: bool,
}

/// What a click in Edit mode picked, for the session to select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ElementPick {
    /// The element under the click; `None` for empty space.
    pub(crate) element: Option<Element>,
    /// Which edited mesh the element belongs to (the address of the view's copy), so a pick made on a mesh the
    /// session has since changed is dropped.
    pub(crate) mesh: usize,
    /// Shift was held: add to the selection rather than replace it.
    pub(crate) extend: bool,
}

/// What the view keeps for the session, which owns the document and the selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ViewAction {
    /// A click, to select what it picked.
    Pick(Pick),
    /// A click in Edit mode, to select the element it picked.
    PickElement(ElementPick),
    /// A finished handle drag, to make to the selection.
    Edit(Edit),
    /// A finished knife line in Edit mode, from where it started to where it ended, to cut the mesh along.
    Knife([Vec2; 2]),
}

/// A knife line being drawn: which pointer draws it, where it started and where the pointer is now.
#[derive(Clone, Copy, Debug)]
struct KnifeLine {
    pointer: u32,
    from: Vec2,
    to: Vec2,
}

/// A drag on one of the handles, under way.
#[derive(Clone, Copy, Debug)]
struct HandleDrag {
    pointer: u32,
    handle: Handle,
    /// The handles as they were when the drag started, which the whole drag is measured against.
    gizmo: Gizmo,
    start: Vec2,
    /// What the drag makes so far; `None` until it can say.
    edit: Option<Edit>,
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
    /// What a drag in the view does when it doesn't start on a handle.
    pub(crate) tool: Tool,
    /// How the view draws meshes.
    pub(crate) shading: Shading,
    /// A handle drag under way.
    handle: Option<HandleDrag>,
    /// A knife line being drawn.
    knife: Option<KnifeLine>,
    /// A finished handle drag the session hasn't made yet, still shown so the selection doesn't jump back meanwhile.
    held: Option<Edit>,
    /// Clicks and handle drags not yet taken by the session.
    actions: Vec<ViewAction>,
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
            tool: Tool::Select,
            shading: Shading::Solid,
            handle: None,
            knife: None,
            held: None,
            actions: Vec::new(),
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
        self.held = None;
        self.dirty = true;
    }

    pub(crate) fn set_shading(&mut self, shading: Shading) {
        self.shading = shading;
        self.dirty = true;
    }

    /// Switches what a drag does, and lets go of any handle drag under way.
    pub(crate) fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.handle = None;
        self.knife = None;
        self.dirty = true;
    }

    /// Notes why something the view kept for the session couldn't be made, for `viewport.stats` to tell.
    pub(crate) fn note_error(&mut self, reason: String) {
        self.error = Some(reason);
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

    /// The object drawn at pixel `x`, `y` of the view, as the engine names it; `None` for empty space.
    pub(crate) fn pick_at(&self, x: f32, y: f32) -> Option<u64> {
        self.scene.pick(&self.camera, self.width, self.height, x, y, PICK_REACH * self.scale)
    }

    /// The clicks and handle drags made since the session last took them, oldest first.
    pub(crate) fn take_actions(&mut self) -> Vec<ViewAction> {
        std::mem::take(&mut self.actions)
    }

    fn keep(&mut self, action: ViewAction) {
        if self.actions.len() < MAX_ACTIONS {
            self.actions.push(action);
        }
    }

    /// The element of the edited mesh drawn at pixel `x`, `y`, with the address of the mesh it belongs to; `None`
    /// outside Edit mode. Where the view draws no faces, or see-through ones, hidden elements can be picked too.
    pub(crate) fn pick_element_at(&self, x: f32, y: f32) -> Option<(Option<Element>, usize)> {
        let edit = self.scene.edit.as_ref()?;
        let see_through = matches!(self.shading, Shading::Wireframe | Shading::XRay);
        let element = self.scene.pick_element(&self.camera, self.width, self.height, Vec2::new(x, y), PICK_REACH * self.scale, see_through);
        Some((element, Arc::as_ptr(&edit.mesh) as usize))
    }

    fn click(&mut self, x: f32, y: f32, extend: bool) {
        if let Some((element, mesh)) = self.pick_element_at(x, y) {
            self.keep(ViewAction::PickElement(ElementPick { element, mesh, extend }));
            return;
        }
        let id = self.pick_at(x, y);
        self.keep(ViewAction::Pick(Pick { id, extend }));
    }

    /// The camera the view looks through and its size in pixels.
    pub(crate) fn lens(&self) -> (OrbitCamera, u32, u32) {
        (self.camera, self.width, self.height)
    }

    fn screen(&self) -> Screen<'_> {
        Screen { camera: &self.camera, width: self.width, height: self.height, scale: self.scale }
    }

    /// The scene and handles as they look now, with a handle drag under way, or one waiting for the session, shown.
    fn shown(&self) -> (Arc<RenderScene>, Option<Gizmo>) {
        let edit = self.handle.and_then(|h| h.edit).or(self.held);
        let scene = match &edit {
            Some(edit) => Arc::new(self.scene.edited(edit)),
            None => Arc::clone(&self.scene),
        };
        let gizmo = scene.active.and_then(|active| Gizmo::new(self.tool, active)).map(|g| Gizmo { hot: self.handle.map(|h| h.handle), ..g });
        (scene, gizmo)
    }

    /// Starts a handle drag when `s` goes down on a handle; false when it misses them.
    fn begin_handle(&mut self, s: &InputSample) -> bool {
        let Some(gizmo) = self.scene.active.and_then(|active| Gizmo::new(self.tool, active)) else { return false };
        let start = Vec2::new(s.x, s.y);
        let Some(handle) = gizmo.hit(&self.screen(), start) else { return false };
        self.handle = Some(HandleDrag { pointer: s.pointer, handle, gizmo, start, edit: None });
        self.dirty = true;
        true
    }

    /// Follows a handle drag with `s`; false when `s` belongs to no handle drag.
    fn follow_handle(&mut self, s: &InputSample) -> bool {
        let Some(drag) = self.handle.filter(|h| h.pointer == s.pointer) else { return false };
        let edit = drag.gizmo.drag(drag.handle, &self.screen(), drag.start, Vec2::new(s.x, s.y), drag.edit).or(drag.edit);
        self.handle = Some(HandleDrag { edit, ..drag });
        self.dirty = true;
        true
    }

    /// Ends a handle drag as `s` lets go, keeping what it made for the session; false when `s` belongs to none.
    fn end_handle(&mut self, s: &InputSample) -> bool {
        if !self.follow_handle(s) {
            return false;
        }
        if let Some(edit) = self.handle.take().and_then(|h| h.edit).filter(|e| !e.is_nothing()) {
            self.held = Some(edit);
            self.keep(ViewAction::Edit(edit));
        }
        true
    }

    /// Drops a handle drag, leaving the selection as it was.
    fn cancel_handle(&mut self, pointer: Option<u32>) {
        if self.handle.is_some_and(|h| pointer.is_none_or(|p| p == h.pointer)) {
            self.handle = None;
            self.dirty = true;
        }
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
        let (scene, gizmo) = self.shown();
        let renderer = match &mut self.renderer {
            Some(r) => r,
            None => self.renderer.insert(ViewRenderer::new(Gpu::shared().map_err(|e| format!("the 3D view can't draw: {e}"))?)),
        };
        let overlay = Overlay { strokes: &self.strokes, scale: self.scale, gizmo, knife: self.knife.map(|k| [k.from, k.to]) };
        let (width, height, shading) = (self.width, self.height, self.shading);
        renderer.render(&Frame { width, height, scene: &scene, camera: &self.camera, style: &self.style, shading, overlay: &overlay })
    }

    fn present(&mut self) -> Result<Option<bool>, String> {
        if self.surface.is_none() {
            return Ok(None);
        }
        if !self.dirty {
            return Ok(Some(false));
        }
        // Includes waiting for the window to free a buffer, which with vsync can be up to a display refresh.
        let started = Instant::now();
        let (scene, gizmo) = self.shown();
        let Some(surface) = self.surface.as_mut() else { return Ok(None) };
        let renderer = match &mut self.renderer {
            Some(r) => r,
            None => self.renderer.insert(ViewRenderer::new(Gpu::shared().map_err(|e| format!("the 3D view can't draw: {e}"))?)),
        };
        let overlay = Overlay { strokes: &self.strokes, scale: self.scale, gizmo, knife: self.knife.map(|k| [k.from, k.to]) };
        let (width, height, shading) = (self.width, self.height, self.shading);
        let frame = Frame { width, height, scene: &scene, camera: &self.camera, style: &self.style, shading, overlay: &overlay };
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
            "tool": self.tool.name(),
            "shading": self.shading.name(),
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
        self.drop_touches();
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
            self.drop_touches();
            return;
        }
        match s.phase {
            Phase::Down => {
                let mut finger = Pointer::down(Device::Touch, s, input::PRIMARY);
                let alone = !self.pointers.values().any(|p| p.device == Device::Touch);
                // A second finger makes a gesture, so neither is a tap, and it lets go of any handle.
                for other in self.pointers.values_mut().filter(|p| p.device == Device::Touch) {
                    other.moved = true;
                    finger.moved = true;
                }
                if alone && self.begin_handle(s) {
                    finger.moved = true;
                } else {
                    self.cancel_handle(None);
                }
                self.pointers.insert(s.pointer, finger);
            }
            Phase::Move => {
                if self.follow_handle(s) {
                    let scale = self.scale;
                    if let Some(p) = self.pointers.get_mut(&s.pointer) {
                        p.track(s.x, s.y, scale);
                    }
                } else {
                    self.touch_move(s);
                }
            }
            Phase::Up => {
                let handled = self.end_handle(s);
                if let Some(finger) = self.pointers.remove(&s.pointer)
                    && !finger.moved
                    && !handled
                {
                    self.click(s.x, s.y, false);
                }
            }
            Phase::Cancel => {
                self.cancel_handle(Some(s.pointer));
                self.pointers.remove(&s.pointer);
            }
            _ => {}
        }
    }

    /// Lets go of every finger, and of a handle a finger was dragging.
    fn drop_touches(&mut self) {
        if let Some(h) = self.handle
            && self.pointers.get(&h.pointer).is_some_and(|p| p.device == Device::Touch)
        {
            self.cancel_handle(None);
        }
        self.pointers.retain(|_, p| p.device != Device::Touch);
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
        let scale = self.scale;
        if let Some(p) = self.pointers.get_mut(&s.pointer) {
            p.track(s.x, s.y, scale);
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
                let mut pointer = Pointer::down(s.device, s, buttons);
                // In Edit mode the knife draws with the primary button alone; Shift, Ctrl and the others move the view.
                let plain = buttons == input::PRIMARY && s.flags & (input::CTRL | input::SHIFT) == 0;
                if plain && self.tool == Tool::Knife && self.scene.edit.is_some() {
                    let at = Vec2::new(s.x, s.y);
                    self.knife = Some(KnifeLine { pointer: s.pointer, from: at, to: at });
                    pointer.moved = true;
                    self.pointers.insert(s.pointer, pointer);
                    self.dirty = true;
                    return;
                }
                // Only the primary button, with no Ctrl, takes a handle; the others always move the view.
                if buttons == input::PRIMARY && s.flags & input::CTRL == 0 && self.begin_handle(s) {
                    pointer.moved = true;
                }
                self.pointers.insert(s.pointer, pointer);
            }
            Phase::Move => {
                let scale = self.scale;
                if let Some(line) = self.knife.as_mut().filter(|k| k.pointer == s.pointer) {
                    line.to = Vec2::new(s.x, s.y);
                    self.dirty = true;
                    return;
                }
                if self.follow_handle(s) {
                    if let Some(p) = self.pointers.get_mut(&s.pointer) {
                        p.track(s.x, s.y, scale);
                    }
                    return;
                }
                let Some(p) = self.pointers.get_mut(&s.pointer) else { return };
                let (dx, dy) = ((s.x - p.x) / scale, (s.y - p.y) / scale);
                p.track(s.x, s.y, scale);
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
            Phase::Up => {
                if let Some(line) = self.knife.filter(|k| k.pointer == s.pointer) {
                    self.knife = None;
                    self.pointers.remove(&s.pointer);
                    let to = Vec2::new(s.x, s.y);
                    // A tap or a tiny wobble draws no line, so it cuts nothing.
                    if line.from.distance(to) > CLICK_SLOP * self.scale {
                        self.keep(ViewAction::Knife([line.from, to]));
                    }
                    self.dirty = true;
                    return;
                }
                if self.end_handle(s) {
                    self.pointers.remove(&s.pointer);
                    return;
                }
                let Some(p) = self.pointers.remove(&s.pointer) else { return };
                // Only the primary button clicks: the others, the pen's barrel and Ctrl are for moving the view.
                let primary_only = p.buttons & input::PRIMARY != 0 && p.buttons & (input::SECONDARY | input::MIDDLE | input::BARREL) == 0;
                if !p.moved && primary_only && s.flags & input::CTRL == 0 {
                    self.click(s.x, s.y, s.flags & input::SHIFT != 0);
                }
            }
            Phase::Cancel => {
                if self.knife.is_some_and(|k| k.pointer == s.pointer) {
                    self.knife = None;
                    self.dirty = true;
                }
                self.cancel_handle(Some(s.pointer));
                self.pointers.remove(&s.pointer);
            }
            _ => {}
        }
    }
}

fn glam_len(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}
