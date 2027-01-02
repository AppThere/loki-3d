//! Which object is under a point of the view: a ray from the camera through the point, tested against every mesh's
//! triangles, and the empties, which have no surface, found by how near their cross is drawn to the point.
//!
//! In Edit mode, which element of the edited mesh: the nearest vertex or edge drawn within reach of the point, or
//! the face the ray meets first. Unless the view is see-through, an element a surface hides can't be picked.

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::{Element, ElementKind, TriMesh};

use crate::{OrbitCamera, RenderScene};

/// A ray through the world: points `origin + t * direction` for `t` from 0 up, `direction` one unit long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    /// Where the ray starts.
    pub origin: Vec3,
    /// Which way it runs.
    pub direction: Vec3,
}

impl Ray {
    /// The ray from the camera through pixel `x`, `y` of a view `width` by `height` pixels (from its top left
    /// corner), starting on the camera's near plane. `None` for a view with no area.
    pub fn through(camera: &OrbitCamera, width: u32, height: u32, x: f32, y: f32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (width as f32, height as f32);
        let ndc = Vec2::new(x / w * 2.0 - 1.0, 1.0 - y / h * 2.0);
        let inverse = camera.view_projection(w / h).inverse();
        let near = inverse.project_point3(ndc.extend(0.0));
        let far = inverse.project_point3(ndc.extend(1.0));
        let direction = (far - near).normalize_or_zero();
        (near.is_finite() && direction != Vec3::ZERO).then_some(Self { origin: near, direction })
    }
}

impl RenderScene {
    /// The object drawn at pixel `x`, `y` of a view `width` by `height` pixels seen through `camera`: the nearest
    /// mesh the point falls on, or an empty whose cross is drawn within `reach` pixels of it and not behind that mesh.
    /// `None` where the point falls on nothing.
    pub fn pick(&self, camera: &OrbitCamera, width: u32, height: u32, x: f32, y: f32, reach: f32) -> Option<u64> {
        let ray = Ray::through(camera, width, height, x, y)?;
        let mut best: Option<(f32, u64)> = None;
        for m in &self.meshes {
            if let Some(t) = hit_mesh(&m.mesh, &m.model, &ray)
                && best.is_none_or(|(b, _)| t < b)
            {
                best = Some((t, m.id));
            }
        }
        let to_screen = screen_projection(camera, width, height);
        let point = Vec2::new(x, y);
        let mut nearest_empty: Option<(f32, f32, u64)> = None;
        for e in &self.empties {
            let centre = e.model.transform_point3(Vec3::ZERO);
            let near = [Vec3::X, Vec3::Y, Vec3::Z].iter().filter_map(|axis| {
                let a = to_screen(e.model.transform_point3(-*axis * 0.5))?;
                let b = to_screen(e.model.transform_point3(*axis * 0.5))?;
                Some(segment_distance(point, a, b))
            });
            let Some(gap) = near.fold(None, |m: Option<f32>, d| Some(m.map_or(d, |m| m.min(d)))) else { continue };
            if gap <= reach && nearest_empty.is_none_or(|(g, _, _)| gap < g) {
                nearest_empty = Some((gap, (centre - ray.origin).dot(ray.direction), e.id));
            }
        }
        match (best, nearest_empty) {
            (Some((t, _)), Some((_, depth, id))) if depth <= t => Some(id),
            (None, Some((_, _, id))) => Some(id),
            (Some((_, id)), _) => Some(id),
            (None, None) => None,
        }
    }
}

impl RenderScene {
    /// The element of the edited mesh drawn at pixel `at` of a view `width` by `height` pixels seen through
    /// `camera`, of the kind Edit mode picks: the nearest vertex or edge drawn within `reach` pixels of the point, or
    /// the face under it. With `see_through` false, elements hidden behind a surface are passed over. `None` outside
    /// Edit mode, or where the point falls on nothing it can pick.
    pub fn pick_element(&self, camera: &OrbitCamera, width: u32, height: u32, at: Vec2, reach: f32, see_through: bool) -> Option<Element> {
        let edit = self.edit.as_ref()?;
        let mesh = &edit.mesh;
        let to_screen = screen_projection(camera, width, height);
        let point = at;
        // Whether nothing in the scene hides world point `p` from the camera.
        let visible = |p: Vec3| {
            if see_through {
                return true;
            }
            let Some(at) = to_screen(p) else { return false };
            let Some(ray) = Ray::through(camera, width, height, at.x, at.y) else { return false };
            let depth = (p - ray.origin).dot(ray.direction);
            let slack = 1e-4f32.max(depth.abs() * 1e-3);
            self.nearest_surface(&ray).is_none_or(|t| t >= depth - slack)
        };
        match edit.kind {
            ElementKind::Vertex => {
                let mut near: Vec<(f32, Element, Vec3)> = mesh
                    .verts()
                    .filter_map(|v| {
                        let world = edit.model.transform_point3(mesh.position(v)?);
                        let gap = to_screen(world)?.distance(point);
                        (gap <= reach).then_some((gap, Element::Vertex(v), world))
                    })
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                near.into_iter().find(|(_, _, world)| visible(*world)).map(|(_, e, _)| e)
            }
            ElementKind::Edge => {
                let mut near: Vec<(f32, Element, Vec3)> = mesh
                    .edges()
                    .filter_map(|e| {
                        let [a, b] = mesh.edge_verts(e)?.map(|v| mesh.position(v).map(|p| edit.model.transform_point3(p)));
                        let (a, b) = (a?, b?);
                        let (sa, sb) = (to_screen(a)?, to_screen(b)?);
                        let ab = sb - sa;
                        let along = if ab.length_squared() > 0.0 { ((point - sa).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                        let gap = point.distance(sa + ab * along);
                        (gap <= reach).then(|| (gap, Element::Edge(e), a.lerp(b, along)))
                    })
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                near.into_iter().find(|(_, _, world)| visible(*world)).map(|(_, e, _)| e)
            }
            ElementKind::Face => {
                let ray = Ray::through(camera, width, height, at.x, at.y)?;
                let inverse = edit.model.inverse();
                if !inverse.is_finite() {
                    return None;
                }
                let (origin, direction) = (inverse.transform_point3(ray.origin), inverse.transform_vector3(ray.direction));
                let (t, face) = mesh
                    .faces()
                    .filter_map(|f| {
                        let t = mesh
                            .face_triangles(f)
                            .into_iter()
                            .filter_map(|[a, b, c]| hit_triangle(origin, direction, a, b, c))
                            .fold(None, |best: Option<f32>, t| Some(best.map_or(t, |b| b.min(t))))?;
                        Some((t, f))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))?;
                let slack = 1e-4f32.max(t.abs() * 1e-3);
                (see_through || self.nearest_surface(&ray).is_none_or(|s| s >= t - slack)).then_some(Element::Face(face))
            }
        }
    }

    /// How far along `ray` it first meets any mesh in the scene.
    fn nearest_surface(&self, ray: &Ray) -> Option<f32> {
        self.meshes.iter().filter_map(|m| hit_mesh(&m.mesh, &m.model, ray)).fold(None, |best: Option<f32>, t| Some(best.map_or(t, |b| b.min(t))))
    }
}

/// How far along `ray` it first meets `mesh` placed by `model`, in world units; `None` when it misses.
fn hit_mesh(mesh: &TriMesh, model: &Mat4, ray: &Ray) -> Option<f32> {
    let inverse = model.inverse();
    if !inverse.is_finite() {
        return None;
    }
    // In the mesh's own space the direction is left unnormalised, so distances along it stay the world's.
    let origin = inverse.transform_point3(ray.origin);
    let direction = inverse.transform_vector3(ray.direction);
    let (lo, hi) = mesh.bounds()?;
    if !hits_box(origin, direction, lo, hi) {
        return None;
    }
    let p = &mesh.positions;
    mesh.indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|tri| {
            let [a, b, c] = tri.map(|i| p.get(i as usize).copied());
            hit_triangle(origin, direction, a?, b?, c?)
        })
        .fold(None, |best: Option<f32>, t| Some(best.map_or(t, |b| b.min(t))))
}

/// Whether the ray meets the box from `lo` to `hi` anywhere ahead of its origin (the slab test).
fn hits_box(origin: Vec3, direction: Vec3, lo: Vec3, hi: Vec3) -> bool {
    let (mut near, mut far) = (0f32, f32::INFINITY);
    for axis in 0..3 {
        let (o, d) = (origin[axis], direction[axis]);
        if d.abs() < 1e-12 {
            if o < lo[axis] || o > hi[axis] {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((lo[axis] - o) / d, (hi[axis] - o) / d);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
        if near > far {
            return false;
        }
    }
    true
}

/// Where the ray meets triangle `a`, `b`, `c` from either side, as a distance along it; `None` when it misses.
fn hit_triangle(origin: Vec3, direction: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let p = direction.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(ab);
    let v = direction.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = ac.dot(q) * inv;
    (t >= 0.0).then_some(t)
}

/// World space to the view's pixels, from its top left corner; `None` for a point behind the camera.
pub fn screen_projection(camera: &OrbitCamera, width: u32, height: u32) -> impl Fn(Vec3) -> Option<Vec2> {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let view_projection = camera.view_projection(w / h);
    move |p: Vec3| {
        let clip = view_projection * p.extend(1.0);
        (clip.w > 0.0).then(|| Vec2::new((clip.x / clip.w + 1.0) / 2.0 * w, (1.0 - clip.y / clip.w) / 2.0 * h))
    }
}

/// The distance from `p` to the segment from `a` to `b`.
pub(crate) fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let along = if ab.length_squared() > 0.0 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * along)
}
