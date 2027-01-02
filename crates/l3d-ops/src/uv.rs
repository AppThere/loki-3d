//! Unwrapping: laying a mesh's faces out flat on the texture square.
//!
//! The faces are split into charts along the edges marked as seams, open borders and edges where more than two faces
//! meet. Each chart is flattened by least squares conformal maps (Lévy, Petitjean, Ray and Maillot, "Least Squares
//! Conformal Maps for Automatic Texture Atlas Generation", SIGGRAPH 2002): the layout that keeps every triangle's
//! angles as close as it can, found by solving a sparse linear system with two corners pinned. The system is solved
//! with the conjugate gradient method, preconditioned by its diagonal. Each chart is then scaled so its area on the
//! texture matches its area on the surface, turned so its longest spread runs across, and the charts are packed in
//! rows into the square.

use std::collections::HashMap;

use glam::{DVec2, DVec3, Vec2};
use l3d_mesh::{EdgeId, EditMesh, FaceId};

/// The most faces [`unwrap`] lays out in one go.
pub const MAX_UNWRAP_FACES: usize = 20_000;

/// The widest gap [`unwrap`] leaves between charts, as a share of the square's side.
pub const MAX_UNWRAP_MARGIN: f32 = 0.25;

/// The most steps the solver takes for one chart.
const MAX_STEPS: usize = 4_000;

/// What [`unwrap`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct Unwrapped {
    /// How many pieces the seams cut the surface into, each laid out on its own.
    pub charts: usize,
    /// How many faces were laid out.
    pub faces: usize,
    /// How many charts close up on themselves with no seam or border to open them, such as a whole sphere. These
    /// can't lie flat, so they come out folded over; a seam around them opens them.
    pub closed: usize,
}

/// Lays every face of `mesh` out on the texture square from 0 to 1, replacing any places its corners had: see the
/// [module](self) for how. Charts keep `margin` apart, as a share of the square's side, about. A mesh with no faces,
/// more than [`MAX_UNWRAP_FACES`], or a margin outside 0 to [`MAX_UNWRAP_MARGIN`] is refused, and the mesh is then
/// left as it was.
pub fn unwrap(mesh: &mut EditMesh, margin: f32) -> Result<Unwrapped, String> {
    if !(margin.is_finite() && (0.0..=MAX_UNWRAP_MARGIN).contains(&margin)) {
        return Err(format!("the margin goes from 0 to {MAX_UNWRAP_MARGIN}, not {margin}"));
    }
    let faces: Vec<FaceId> = mesh.faces().collect();
    if faces.is_empty() {
        return Err("the mesh has no faces to unwrap".to_owned());
    }
    if faces.len() > MAX_UNWRAP_FACES {
        return Err(format!("the mesh has {} faces, and unwrap lays out up to {MAX_UNWRAP_FACES}", faces.len()));
    }
    let layout = Layout::of(mesh, &faces);
    let mut charts: Vec<Chart> = layout.charts.iter().map(|faces| Chart::flatten(mesh, &layout, faces)).collect();
    pack(&mut charts, f64::from(margin));
    let closed = charts.iter().filter(|c| c.closed).count();
    for chart in &charts {
        for (f, corners) in &chart.faces {
            let uvs: Vec<Vec2> = corners.iter().map(|&i| chart.uv.get(i).copied().unwrap_or_default().as_vec2()).collect();
            mesh.set_face_uvs(*f, &uvs)?;
        }
    }
    Ok(Unwrapped { charts: charts.len(), faces: faces.len(), closed })
}

/// Which faces lie together in each chart, and which corners of a chart are one point on the texture.
struct Layout {
    /// Each chart's faces.
    charts: Vec<Vec<FaceId>>,
    /// Each face's first corner's number: a face's corners are numbered from there in order.
    first: HashMap<FaceId, usize>,
    /// For each corner, the corner whose point on the texture it shares: corners meet across an edge that doesn't cut.
    point: Vec<usize>,
    /// The edges that don't cut: each joins two faces and is no seam.
    joins: HashMap<EdgeId, [FaceId; 2]>,
}

impl Layout {
    fn of(mesh: &EditMesh, faces: &[FaceId]) -> Self {
        let mut first = HashMap::with_capacity(faces.len());
        let mut count = 0;
        for f in faces {
            first.insert(*f, count);
            count += mesh.face_len(*f).unwrap_or(0);
        }
        let mut corners = Sets::new(count);
        let mut pieces = Sets::new(faces.len());
        let face_index: HashMap<FaceId, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        let mut joins = HashMap::new();
        for e in mesh.edges() {
            let around = mesh.edge_faces(e);
            let ([a, b], Some([p, q])) = (around.as_slice(), mesh.edge_verts(e)) else { continue };
            if mesh.is_seam(e) || a == b {
                continue;
            }
            let (Some(&ia), Some(&ib)) = (face_index.get(a), face_index.get(b)) else { continue };
            pieces.join(ia, ib);
            joins.insert(e, [*a, *b]);
            for v in [p, q] {
                let at = |f: &FaceId| Some(first.get(f)? + mesh.face_verts(*f).iter().position(|x| *x == v)?);
                if let (Some(x), Some(y)) = (at(a), at(b)) {
                    corners.join(x, y);
                }
            }
        }
        let mut charts: Vec<Vec<FaceId>> = Vec::new();
        let mut chart_of = HashMap::new();
        for (i, f) in faces.iter().enumerate() {
            let root = pieces.root(i);
            let c = *chart_of.entry(root).or_insert_with(|| {
                charts.push(Vec::new());
                charts.len() - 1
            });
            if let Some(chart) = charts.get_mut(c) {
                chart.push(*f);
            }
        }
        let point = (0..count).map(|i| corners.root(i)).collect();
        Self { charts, first, point, joins }
    }
}

/// One chart: its faces' corners as indices into its points, and where each point lies on the texture.
struct Chart {
    faces: Vec<(FaceId, Vec<usize>)>,
    uv: Vec<DVec2>,
    closed: bool,
}

impl Chart {
    /// Lays `faces` out flat, at their size on the surface, with no cut across them.
    fn flatten(mesh: &EditMesh, layout: &Layout, faces: &[FaceId]) -> Self {
        let mut number: HashMap<usize, usize> = HashMap::new();
        let mut points: Vec<DVec3> = Vec::new();
        let mut chart_faces = Vec::with_capacity(faces.len());
        let mut closed = true;
        for f in faces {
            let start = layout.first.get(f).copied().unwrap_or(0);
            let verts = mesh.face_verts(*f);
            let mut corners = Vec::with_capacity(verts.len());
            for (k, v) in verts.iter().enumerate() {
                let root = layout.point.get(start + k).copied().unwrap_or(start + k);
                let i = *number.entry(root).or_insert_with(|| {
                    points.push(mesh.position(*v).unwrap_or_default().as_dvec3());
                    points.len() - 1
                });
                corners.push(i);
            }
            if mesh.face_edges(*f).iter().any(|e| !layout.joins.contains_key(e)) {
                closed = false;
            }
            chart_faces.push((*f, corners));
        }
        let mut triangles = Vec::new();
        for (f, corners) in &chart_faces {
            for t in mesh.face_triangle_corners(*f) {
                if let (Some(&a), Some(&b), Some(&c)) = (corners.get(t[0]), corners.get(t[1]), corners.get(t[2])) {
                    triangles.push([a, b, c]);
                }
            }
        }
        let uv = conformal(&points, &triangles);
        let mut chart = Self { faces: chart_faces, uv, closed };
        chart.settle(&points, &triangles);
        chart
    }

    /// Scales the chart so its area on the texture is its area on the surface, mirrors it if it came out inside out,
    /// and turns it so its longest spread runs across.
    fn settle(&mut self, points: &[DVec3], triangles: &[[usize; 3]]) {
        let at = |uv: &[DVec2], i: usize| uv.get(i).copied().unwrap_or_default();
        let mut surface = 0.0;
        let mut flat = 0.0;
        for &[a, b, c] in triangles {
            let p = |i: usize| points.get(i).copied().unwrap_or_default();
            surface += (p(b) - p(a)).cross(p(c) - p(a)).length() / 2.0;
            flat += (at(&self.uv, b) - at(&self.uv, a)).perp_dot(at(&self.uv, c) - at(&self.uv, a)) / 2.0;
        }
        if flat < 0.0 {
            for uv in &mut self.uv {
                uv.x = -uv.x;
            }
            flat = -flat;
        }
        let scale = if flat > f64::MIN_POSITIVE && surface > 0.0 { (surface / flat).sqrt() } else { 1.0 };
        let n = self.uv.len().max(1) as f64;
        let centre = self.uv.iter().sum::<DVec2>() / n;
        let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
        for uv in &self.uv {
            let d = *uv - centre;
            (xx, xy, yy) = (xx + d.x * d.x, xy + d.x * d.y, yy + d.y * d.y);
        }
        // The angle of the spread's main axis, from the covariance of the points.
        let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
        let turn = DVec2::from_angle(-angle);
        for uv in &mut self.uv {
            *uv = turn.rotate(*uv - centre) * scale;
            if !uv.is_finite() {
                *uv = DVec2::ZERO;
            }
        }
    }

    /// The chart's lowest and highest corners on the texture.
    fn bounds(&self) -> (DVec2, DVec2) {
        let first = self.uv.first().copied().unwrap_or_default();
        self.uv.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }
}

/// The least squares conformal layout of the surface of `triangles` over `points`, at about the surface's size.
fn conformal(points: &[DVec3], triangles: &[[usize; 3]]) -> Vec<DVec2> {
    let n = points.len();
    let mut start = planar(points, triangles);
    if n < 3 {
        return start;
    }
    // Two points far apart are pinned, the first at the origin and the second as far along the first axis as they
    // are apart on the surface, so the layout comes out near the surface's size. The first guess is moved to match.
    let far = |from: DVec3| (0..n).max_by(|&i, &j| points[i].distance_squared(from).total_cmp(&points[j].distance_squared(from))).unwrap_or(0);
    let p = far(points[0]);
    let q = far(points[p]);
    let apart = points[p].distance(points[q]);
    if p == q || apart <= f64::MIN_POSITIVE {
        return start;
    }
    let (from, to) = (start[p], start[q]);
    let seen = to - from;
    let turn = if seen.length() > apart * 1e-6 { DVec2::from_angle(-seen.to_angle()) * (apart / seen.length()) } else { DVec2::X };
    for uv in &mut start {
        *uv = turn.rotate(*uv - from);
    }
    start[p] = DVec2::ZERO;
    start[q] = DVec2::new(apart, 0.0);

    // Each triangle gives two rows, the real and imaginary parts of Σ W_j U_j / √area, where W_j is the triangle's
    // edge opposite corner j in its own plane as a complex number and U_j = u_j + i v_j is where corner j goes. The
    // sum is zero exactly when the map keeps the triangle's angles (the map's derivative in z̄ is zero).
    let mut rows: Vec<([usize; 3], [f64; 3], [f64; 3])> = Vec::with_capacity(triangles.len());
    for &t in triangles {
        let [a, b, c] = t.map(|i| points.get(i).copied().unwrap_or_default());
        let x = b - a;
        let normal = x.cross(c - a);
        let double_area = normal.length();
        let length = x.length();
        if double_area <= 1e-12 * length.max(1e-300).powi(2) || length <= f64::MIN_POSITIVE {
            continue;
        }
        let x = x / length;
        let y = (normal / double_area).cross(x);
        let local = [DVec2::ZERO, DVec2::new(length, 0.0), DVec2::new((c - a).dot(x), (c - a).dot(y))];
        let w = |j: usize| local[(j + 2) % 3] - local[(j + 1) % 3];
        let s = 1.0 / (double_area / 2.0).sqrt();
        rows.push((t, [w(0).x * s, w(1).x * s, w(2).x * s], [w(0).y * s, w(1).y * s, w(2).y * s]));
    }

    // The unknowns: every u, then every v. Pinned points, and points no triangle with area holds, stay where the first
    // guess puts them.
    let mut diagonal = vec![0.0; 2 * n];
    for (t, re, im) in &rows {
        for k in 0..3 {
            let sq = re[k] * re[k] + im[k] * im[k];
            diagonal[t[k]] += sq;
            diagonal[n + t[k]] += sq;
        }
    }
    let fixed: Vec<bool> = (0..2 * n).map(|i| i % n == p || i % n == q || diagonal[i] <= 0.0).collect();
    let mut x = vec![0.0; 2 * n];
    for (i, uv) in start.iter().enumerate() {
        x[i] = uv.x;
        x[n + i] = uv.y;
    }

    // N·v for N = AᵀA, the normal equations of the rows.
    let apply = |v: &[f64], out: &mut [f64]| {
        out.iter_mut().for_each(|o| *o = 0.0);
        for (t, re, im) in &rows {
            let (mut real, mut imag) = (0.0, 0.0);
            for k in 0..3 {
                let (u, w) = (v[t[k]], v[n + t[k]]);
                real += re[k] * u - im[k] * w;
                imag += im[k] * u + re[k] * w;
            }
            for k in 0..3 {
                out[t[k]] += re[k] * real + im[k] * imag;
                out[n + t[k]] += -im[k] * real + re[k] * imag;
            }
        }
    };
    let mut ax = vec![0.0; 2 * n];
    apply(&x, &mut ax);
    let mut r: Vec<f64> = (0..2 * n).map(|i| if fixed[i] { 0.0 } else { -ax[i] }).collect();
    let precondition = |r: &[f64]| -> Vec<f64> { (0..2 * n).map(|i| if fixed[i] { 0.0 } else { r[i] / diagonal[i] }).collect() };
    let mut z = precondition(&r);
    let mut d = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    // The solver stops when the residual is a small share of the pins' pull on the rest, the residual with every other
    // point at the origin, so a good first guess finishes early rather than being refined past what shows.
    let pins: Vec<f64> = (0..2 * n).map(|i| if i % n == p || i % n == q { x[i] } else { 0.0 }).collect();
    let mut pull = vec![0.0; 2 * n];
    apply(&pins, &mut pull);
    let first: f64 = (0..2 * n).filter(|i| !fixed[*i]).map(|i| pull[i] * pull[i] / diagonal[i]).sum();
    let mut nd = vec![0.0; 2 * n];
    for _ in 0..MAX_STEPS {
        if rz.abs() <= first * 1e-16 || rz.abs() <= f64::MIN_POSITIVE {
            break;
        }
        apply(&d, &mut nd);
        nd.iter_mut().zip(&fixed).for_each(|(v, f)| {
            if *f {
                *v = 0.0;
            }
        });
        let dnd: f64 = d.iter().zip(&nd).map(|(a, b)| a * b).sum();
        if dnd <= 0.0 || !dnd.is_finite() {
            break;
        }
        let alpha = rz / dnd;
        x.iter_mut().zip(&d).for_each(|(x, d)| *x += alpha * d);
        r.iter_mut().zip(&nd).for_each(|(r, nd)| *r -= alpha * nd);
        z = precondition(&r);
        let next: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = next / rz;
        rz = next;
        d.iter_mut().zip(&z).for_each(|(d, z)| *d = z + beta * *d);
    }
    let out: Vec<DVec2> = (0..n).map(|i| DVec2::new(x[i], x[n + i])).collect();
    if out.iter().all(|p| p.is_finite()) { out } else { start }
}

/// A first guess: the points seen along the way the surface faces on the whole, at their size.
fn planar(points: &[DVec3], triangles: &[[usize; 3]]) -> Vec<DVec2> {
    let p = |i: usize| points.get(i).copied().unwrap_or_default();
    let normal: DVec3 = triangles.iter().map(|&[a, b, c]| (p(b) - p(a)).cross(p(c) - p(a))).sum();
    let normal = normal.try_normalize().unwrap_or(DVec3::Z);
    let x = normal.any_orthonormal_vector();
    let y = normal.cross(x);
    points.iter().map(|q| DVec2::new(q.dot(x), q.dot(y))).collect()
}

/// Packs the charts in rows into the square from 0 to 1, tallest first, about `margin` of the side apart.
fn pack(charts: &mut [Chart], margin: f64) {
    let boxes: Vec<(DVec2, DVec2)> = charts.iter().map(Chart::bounds).collect();
    let size = |i: usize| boxes.get(i).map(|(lo, hi)| *hi - *lo).unwrap_or_default();
    let area: f64 = (0..charts.len()).map(|i| size(i).x * size(i).y).sum();
    let widest = (0..charts.len()).map(|i| size(i).x).fold(0.0, f64::max);
    let tallest = (0..charts.len()).map(|i| size(i).y).fold(0.0, f64::max);
    let side = area.sqrt().max(widest).max(tallest);
    let gap = margin * side;
    let row_width = (area.sqrt() + gap * (charts.len() as f64).sqrt()).max(widest + 2.0 * gap);
    let mut order: Vec<usize> = (0..charts.len()).collect();
    order.sort_by(|a, b| size(*b).y.total_cmp(&size(*a).y));
    let mut places = vec![DVec2::ZERO; charts.len()];
    let (mut x, mut y, mut row) = (gap, gap, 0.0f64);
    for i in order {
        let s = size(i);
        if x > gap && x + s.x + gap > row_width {
            (x, y, row) = (gap, y + row + gap, 0.0);
        }
        places[i] = DVec2::new(x, y);
        x += s.x + gap;
        row = row.max(s.y);
    }
    let height = y + row + gap;
    let extent = row_width.max(height);
    let scale = if extent > f64::MIN_POSITIVE { 1.0 / extent } else { 1.0 };
    for (i, chart) in charts.iter_mut().enumerate() {
        let lo = boxes.get(i).map(|b| b.0).unwrap_or_default();
        for uv in &mut chart.uv {
            *uv = (*uv - lo + places[i]) * scale;
        }
    }
}

/// Disjoint sets with path halving, for joining corners and faces.
struct Sets(Vec<usize>);

impl Sets {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    fn root(&mut self, mut i: usize) -> usize {
        while let Some(&parent) = self.0.get(i) {
            if parent == i {
                break;
            }
            let grand = self.0.get(parent).copied().unwrap_or(parent);
            if let Some(slot) = self.0.get_mut(i) {
                *slot = grand;
            }
            i = grand;
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b
            && let Some(slot) = self.0.get_mut(a)
        {
            *slot = b;
        }
    }
}
