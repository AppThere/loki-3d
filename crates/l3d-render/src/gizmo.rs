//! The handles drawn on the selection for moving, turning and scaling it by dragging.
//!
//! A [`Gizmo`] sits on the active object. Its shapes are worked out on screen, the same size at any distance, and the
//! same shapes serve for drawing the handles ([`Gizmo::shapes`]) and for finding which one a pointer took
//! ([`Gizmo::hit`]). A drag on a handle comes out as an [`Edit`], which the engine turns into the `object.move`,
//! `object.rotate` or `object.scale` command, and which [`RenderScene::edited`] shows while the drag goes on.
//!
//! * Move: an arrow along each of the world's axes; dragging one slides the selection along it.
//! * Turn: a ring around each of the world's axes; dragging along one turns each selected object about its own origin.
//! * Scale: a line with a square end along each of the active object's own axes, and a square in the middle; dragging
//!   one stretches the selection along that axis, and the middle one scales it evenly.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec2, Vec3};

use crate::pick::{Ray, screen_projection, segment_distance};
use crate::{OrbitCamera, RenderScene};

/// Points from the centre of the handles to the end of each.
const ARM_POINTS: f32 = 80.0;
/// How near, in points, a pointer must come to a handle to take it.
const GRAB_POINTS: f32 = 10.0;
/// Half the side of the scale tool's middle square, in points.
const CENTRE_POINTS: f32 = 7.0;
const RING_SEGMENTS: usize = 64;
/// The smallest factor a scale drag goes down to, so a drag past the middle never flattens or flips the selection.
const MIN_FACTOR: f32 = 0.01;

/// What a drag in the view does: move the camera and pick (select), or work the selection's handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
    /// In Edit mode, a drag draws a straight line to cut the faces along.
    Knife,
}

impl Tool {
    pub const ALL: [Self; 5] = [Self::Select, Self::Move, Self::Rotate, Self::Scale, Self::Knife];

    /// The tool's name in the command interface.
    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Move => "move",
            Self::Rotate => "rotate",
            Self::Scale => "scale",
            Self::Knife => "knife",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }
}

/// One of a gizmo's handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// The handle along (or, for turning, around) axis 0, 1 or 2 of [`Gizmo::axes`].
    Axis(usize),
    /// The scale tool's middle square.
    Centre,
}

/// A change a handle drag makes to the selection, in the terms of the engine's transform commands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    /// Slide by this far along the world's axes.
    Move(Vec3),
    /// Turn about the world's axis 0, 1 or 2 by degrees, each object about its own origin.
    Rotate { axis: usize, degrees: f32 },
    /// Stretch by these factors along each object's own axes.
    Scale(Vec3),
}

impl Edit {
    /// Where an object drawn at `model` ends up, when it moves with the selected object whose world matrix is
    /// `carrier` (itself, when it is selected and none of its ancestors is).
    pub fn apply(&self, model: Mat4, carrier: Mat4) -> Mat4 {
        match *self {
            Self::Move(by) => Mat4::from_translation(by) * model,
            Self::Rotate { axis, degrees } => {
                let origin = carrier.transform_point3(Vec3::ZERO);
                let turn = Quat::from_axis_angle(world_axis(axis), degrees.to_radians());
                Mat4::from_translation(origin) * Mat4::from_quat(turn) * Mat4::from_translation(-origin) * model
            }
            Self::Scale(factors) => {
                let inverse = carrier.inverse();
                if carrier.determinant().abs() < 1e-12 || !inverse.is_finite() {
                    return model;
                }
                carrier * Mat4::from_scale(factors) * inverse * model
            }
        }
    }

    /// Whether the edit leaves everything where it was.
    pub fn is_nothing(&self) -> bool {
        match *self {
            Self::Move(by) => by == Vec3::ZERO,
            Self::Rotate { degrees, .. } => degrees == 0.0,
            Self::Scale(factors) => factors == Vec3::ONE,
        }
    }
}

fn world_axis(i: usize) -> Vec3 {
    [Vec3::X, Vec3::Y, Vec3::Z].get(i).copied().unwrap_or(Vec3::X)
}

/// A view's size and camera, for working out where the handles fall on it.
#[derive(Clone, Copy, Debug)]
pub struct Screen<'a> {
    pub camera: &'a OrbitCamera,
    pub width: u32,
    pub height: u32,
    /// Pixels a point, so the handles keep their size on dense screens.
    pub scale: f32,
}

impl Screen<'_> {
    fn ray(&self, p: Vec2) -> Option<Ray> {
        Ray::through(self.camera, self.width, self.height, p.x, p.y)
    }

    fn project(&self, p: Vec3) -> Option<Vec2> {
        screen_projection(self.camera, self.width, self.height)(p)
    }

    fn scale(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 }
    }
}

/// The handles for one tool, placed on the active object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    pub tool: Tool,
    /// Where the handles meet: the active object's origin.
    pub origin: Vec3,
    /// The directions of the three handles, each one unit long: the world's axes for moving and turning, the active
    /// object's own for scaling.
    pub axes: [Vec3; 3],
    /// The handle being dragged, drawn in the selection colour.
    pub hot: Option<Handle>,
}

impl Gizmo {
    /// The handles for `tool` on the object at `active`, as the engine's [`RenderScene::active`] gives it. `None` for
    /// the select and knife tools, which have none.
    pub fn new(tool: Tool, active: Mat4) -> Option<Self> {
        if matches!(tool, Tool::Select | Tool::Knife) || !active.is_finite() {
            return None;
        }
        let world = [Vec3::X, Vec3::Y, Vec3::Z];
        let axes = if tool == Tool::Scale {
            let own = [active.x_axis.truncate(), active.y_axis.truncate(), active.z_axis.truncate()];
            std::array::from_fn(|i| own[i].try_normalize().unwrap_or(world[i]))
        } else {
            world
        };
        Some(Self { tool, origin: active.transform_point3(Vec3::ZERO), axes, hot: None })
    }

    /// The handles once `edit` is made: moving takes them along.
    pub fn edited(self, edit: &Edit) -> Self {
        match *edit {
            Edit::Move(by) => Self { origin: self.origin + by, ..self },
            _ => self,
        }
    }

    /// How long a handle is in the world, so that it is [`ARM_POINTS`] long on screen.
    fn arm(&self, screen: &Screen<'_>) -> f32 {
        let camera = screen.camera;
        let eye = camera.eye();
        let forward = (camera.target - eye).normalize_or_zero();
        let depth = (self.origin - eye).dot(forward).max(camera.distance * 0.01);
        let per_pixel = 2.0 * depth * (camera.fov_y / 2.0).tan() / screen.height.max(1) as f32;
        ARM_POINTS * screen.scale() * per_pixel
    }

    /// Two directions at right angles to axis `i` and to each other, for drawing its ring.
    fn ring_basis(&self, i: usize) -> (Vec3, Vec3) {
        let axis = self.axes[i];
        let u = axis.any_orthonormal_vector();
        (u, axis.cross(u))
    }

    /// Each handle's shape as a line through points on screen, in pixels from the view's top left corner. A ring is
    /// closed: its last point is its first.
    pub fn shapes(&self, screen: &Screen<'_>) -> Vec<(Handle, Vec<Vec2>)> {
        let to_screen = |p: Vec3| screen.project(p);
        let arm = self.arm(screen);
        let o = self.origin;
        let mut out = Vec::new();
        for i in 0..3 {
            let points: Option<Vec<Vec2>> = match self.tool {
                Tool::Select | Tool::Knife => None,
                Tool::Move | Tool::Scale => [o, o + self.axes[i] * arm].into_iter().map(&to_screen).collect(),
                Tool::Rotate => {
                    let (u, v) = self.ring_basis(i);
                    (0..=RING_SEGMENTS)
                        .map(|k| {
                            let t = k as f32 / RING_SEGMENTS as f32 * TAU;
                            to_screen(o + (u * t.cos() + v * t.sin()) * arm)
                        })
                        .collect()
                }
            };
            if let Some(points) = points {
                out.push((Handle::Axis(i), points));
            }
        }
        if self.tool == Tool::Scale
            && let Some(c) = to_screen(o)
        {
            let h = CENTRE_POINTS * screen.scale();
            let square = [(-h, -h), (h, -h), (h, h), (-h, h), (-h, -h)].map(|(x, y)| c + Vec2::new(x, y));
            out.push((Handle::Centre, square.to_vec()));
        }
        out
    }

    /// The handle under pixel `p`, if a pointer there would take one.
    pub fn hit(&self, screen: &Screen<'_>, p: Vec2) -> Option<Handle> {
        let shapes = self.shapes(screen);
        // The middle square sits over where the axes meet, so it wins anywhere inside it.
        if let Some((_, square)) = shapes.iter().find(|(h, _)| *h == Handle::Centre)
            && let [a, _, b, ..] = square[..]
            && p.cmpge(a.min(b)).all()
            && p.cmple(a.max(b)).all()
        {
            return Some(Handle::Centre);
        }
        shapes
            .iter()
            .filter_map(|(handle, points)| {
                let gap = points.windows(2).map(|w| segment_distance(p, w[0], w[1])).fold(f32::INFINITY, f32::min);
                (gap <= GRAB_POINTS * screen.scale()).then_some((gap, *handle))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, handle)| handle)
    }

    /// The edit a drag on `handle` from pixel `start` to pixel `now` makes. `previous` is what the drag made a moment
    /// ago, so a turn can go past half a turn without jumping back. `None` while the drag can't say, such as sliding
    /// along an axis that points straight at the camera.
    pub fn drag(&self, handle: Handle, screen: &Screen<'_>, start: Vec2, now: Vec2, previous: Option<Edit>) -> Option<Edit> {
        let along = |i: usize, p: Vec2| closest_on_axis(self.origin, self.axes[i], &screen.ray(p)?);
        match (self.tool, handle) {
            (Tool::Move, Handle::Axis(i)) => Some(Edit::Move(world_axis(i) * (along(i, now)? - along(i, start)?))),
            (Tool::Rotate, Handle::Axis(i)) => {
                let c = screen.project(self.origin)?;
                let (a, b) = (start - c, now - c);
                if a.length() < 1.0 || b.length() < 1.0 {
                    return previous;
                }
                // Screen y runs down, so an angle growing on screen turns clockwise as seen, which is a negative turn
                // about an axis pointing at the viewer.
                let facing = if world_axis(i).dot(screen.camera.eye() - self.origin) >= 0.0 { -1.0 } else { 1.0 };
                let raw = (a.perp_dot(b)).atan2(a.dot(b)).to_degrees() * facing;
                let before = match previous {
                    Some(Edit::Rotate { degrees, .. }) => degrees,
                    _ => 0.0,
                };
                let turns = ((before - raw) / 360.0).round();
                Some(Edit::Rotate { axis: i, degrees: raw + turns * 360.0 })
            }
            (Tool::Scale, Handle::Axis(i)) => {
                let (from, to) = (along(i, start)?, along(i, now)?);
                if from.abs() < f32::EPSILON {
                    return None;
                }
                let mut factors = Vec3::ONE;
                factors[i] = (to / from).max(MIN_FACTOR);
                Some(Edit::Scale(factors))
            }
            (Tool::Scale, Handle::Centre) => {
                let c = screen.project(self.origin)?;
                let from = start.distance(c);
                (from >= 1.0).then(|| Edit::Scale(Vec3::splat((now.distance(c) / from).max(MIN_FACTOR))))
            }
            _ => None,
        }
    }
}

/// How far along the axis through `origin` in direction `axis` (one unit long) the point nearest `ray` lies; `None`
/// when the ray runs along the axis, as it does when the axis points at the camera.
fn closest_on_axis(origin: Vec3, axis: Vec3, ray: &Ray) -> Option<f32> {
    let d = ray.direction;
    let w = origin - ray.origin;
    let b = axis.dot(d);
    let denom = 1.0 - b * b;
    // Within about three degrees of pointing down the ray, a small move of the pointer would throw the object far.
    if denom < (PI / 60.0).sin().powi(2) {
        return None;
    }
    let s = (b * d.dot(w) - axis.dot(w)) / denom;
    s.is_finite().then_some(s)
}

impl RenderScene {
    /// The scene as it looks once `edit` is made to the selection: every object carried by a selected one is moved,
    /// turned or scaled with it, as the engine's transform commands would leave it. In Edit mode the selected
    /// elements move instead, as the engine's `mesh.*` transform commands would leave them.
    pub fn edited(&self, edit: &Edit) -> Self {
        let mut out = self.clone();
        if let (Some(overlay), Some(frame)) = (&mut out.edit, self.active)
            && let Ok(moved) = overlay.moved(edit.apply(Mat4::IDENTITY, frame))
        {
            let (triangles, _) = moved.to_tri_mesh();
            let triangles = Arc::new(triangles);
            for m in out.meshes.iter_mut().filter(|m| m.id == overlay.object) {
                m.mesh = Arc::clone(&triangles);
            }
            overlay.mesh = Arc::new(moved);
        }
        for m in &mut out.meshes {
            if let Some(carrier) = m.carrier {
                m.model = edit.apply(m.model, carrier);
            }
        }
        for e in &mut out.empties {
            if let Some(carrier) = e.carrier {
                e.model = edit.apply(e.model, carrier);
            }
        }
        out.active = out.active.map(|a| edit.apply(a, a));
        out
    }
}
