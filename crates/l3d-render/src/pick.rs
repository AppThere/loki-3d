//! Which object is under a point of the view: a ray from the camera through the point, tested against every mesh's
//! triangles, and the empties, which have no surface, found by how near their cross is drawn to the point.

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::TriMesh;

use crate::{OrbitCamera, RenderScene};

/// A ray through the world: points `origin + t * direction` for `t` from 0 up, `direction` one unit long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ray {
    pub(crate) origin: Vec3,
    pub(crate) direction: Vec3,
}

impl Ray {
    /// The ray from the camera through pixel `x`, `y` of a view `width` by `height` pixels (from its top left
    /// corner), starting on the camera's near plane. `None` for a view with no area.
    pub(crate) fn through(camera: &OrbitCamera, width: u32, height: u32, x: f32, y: f32) -> Option<Self> {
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
pub(crate) fn screen_projection(camera: &OrbitCamera, width: u32, height: u32) -> impl Fn(Vec3) -> Option<Vec2> {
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
