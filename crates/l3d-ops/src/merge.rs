//! Merging vertices: each group of vertices becomes one, and the faces and edges that ran between them close up.

use glam::Vec3;
use l3d_mesh::{EditMesh, VertId};
use std::collections::{HashMap, HashSet};

/// What [`merge_verts`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// The vertex each group became, in the order of the groups.
    pub verts: Vec<VertId>,
    /// How many vertices went: the size of each group, less one, summed.
    pub removed: usize,
}

/// The most vertices [`groups_by_distance`] sorts, so a stray call on a huge mesh is refused rather than slow.
pub const MAX_MERGE_VERTS: usize = 1 << 20;

/// Merges each group of vertices into one at its place in `to`. The group's first vertex is kept and moved there; the
/// others go, and every face and edge that used them uses the kept vertex instead. An edge between two vertices of
/// one group shrinks away, a face that ends up with fewer than three corners goes, a face that ends up passing through
/// one vertex twice is split there into the pieces that still have three corners, and a face that ends up on the same
/// vertices as another is dropped, so two coincident surfaces weld into one.
pub fn merge_verts(mesh: &mut EditMesh, groups: &[Vec<VertId>], to: &[Vec3]) -> Result<Merged, String> {
    if groups.len() != to.len() {
        return Err("each group needs one place to merge at".to_owned());
    }
    if to.iter().any(|p| !p.is_finite()) {
        return Err("the place to merge at must be a finite point".to_owned());
    }
    let mut keeper: HashMap<VertId, VertId> = HashMap::new();
    let mut kept = Vec::with_capacity(groups.len());
    for group in groups {
        let &first = group.first().ok_or("a group to merge has no vertices")?;
        for &v in group {
            if mesh.position(v).is_none() {
                return Err("there is no such vertex".to_owned());
            }
            if keeper.insert(v, first).is_some() {
                return Err("a vertex can only be in one group to merge".to_owned());
            }
        }
        kept.push(first);
    }
    let gone: Vec<VertId> = keeper.iter().filter(|(v, k)| v != k).map(|(v, _)| *v).collect();
    let map = |v: VertId| keeper.get(&v).copied().unwrap_or(v);

    // Every face at a vertex that goes is rebuilt on the kept vertices.
    let mut faces: Vec<_> = gone.iter().flat_map(|v| mesh.vert_faces(*v)).collect::<HashSet<_>>().into_iter().collect();
    faces.sort_by_key(|f| mesh.face_verts(*f));
    let rebuilt: Vec<Vec<VertId>> = faces.iter().flat_map(|f| split_at_repeats(mesh.face_verts(*f).into_iter().map(map).collect())).collect();
    // Edges with no face, and edges only the rebuilt faces used, are kept as edges between the kept vertices.
    let mut wires: Vec<[VertId; 2]> = Vec::new();
    for v in &gone {
        for e in mesh.vert_edges(*v) {
            if let Some([a, b]) = mesh.edge_verts(e)
                && mesh.edge_faces(e).is_empty()
            {
                wires.push([map(a), map(b)]);
            }
        }
    }
    for f in faces {
        mesh.remove_face(f)?;
    }
    for v in gone.iter().copied() {
        mesh.remove_vert(v)?;
    }
    for (&v, &p) in kept.iter().zip(to) {
        mesh.set_position(v, p)?;
    }
    for corners in rebuilt {
        let distinct: HashSet<VertId> = corners.iter().copied().collect();
        let on_face = |f| mesh.face_len(f) == Some(distinct.len()) && mesh.face_verts(f).iter().all(|v| distinct.contains(v));
        let duplicate = corners.first().is_some_and(|&a| mesh.vert_faces(a).into_iter().any(on_face));
        if !duplicate {
            mesh.add_face(&corners)?;
        }
    }
    for [a, b] in wires {
        if a != b {
            mesh.add_edge(a, b)?;
        }
    }
    Ok(Merged { verts: kept, removed: gone.len() })
}

/// The corners of a face whose vertices now repeat, cut into simple faces: runs of the same vertex close up to one
/// corner, and where the face comes back to a vertex it passed earlier, the stretch between is cut off as its own
/// face. Pieces with fewer than three corners are dropped.
fn split_at_repeats(corners: Vec<VertId>) -> Vec<Vec<VertId>> {
    let mut out = Vec::new();
    let mut path: Vec<VertId> = Vec::with_capacity(corners.len());
    for v in corners {
        if path.last() == Some(&v) {
            continue;
        }
        if let Some(i) = path.iter().position(|&p| p == v) {
            let piece: Vec<VertId> = path.split_off(i + 1);
            if piece.len() >= 2 {
                out.push(std::iter::once(v).chain(piece).collect());
            }
            continue;
        }
        path.push(v);
    }
    out.push(path);
    out.retain(|piece| piece.len() >= 3);
    out
}

/// Sorts `verts` into groups that lie within `distance` of each other, where a vertex near a vertex near a third joins
/// all three. Each group comes with the centre of its vertices, ready for [`merge_verts`]; vertices with nothing near
/// are left out. `place` gives where each vertex is measured, so a caller can measure in the world rather than the
/// mesh's own space.
pub fn groups_by_distance(
    mesh: &EditMesh,
    verts: &[VertId],
    distance: f32,
    place: impl Fn(Vec3) -> Vec3,
) -> Result<(Vec<Vec<VertId>>, Vec<Vec3>), String> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err("the distance to merge within must be a positive number".to_owned());
    }
    if verts.len() > MAX_MERGE_VERTS {
        return Err(format!("merging by distance sorts at most {MAX_MERGE_VERTS} vertices"));
    }
    let mut points = Vec::with_capacity(verts.len());
    for &v in verts {
        let p = place(mesh.position(v).ok_or("there is no such vertex")?);
        if !p.is_finite() {
            return Err("a vertex is too far out to measure".to_owned());
        }
        points.push(p);
    }
    let cell = |p: Vec3| {
        let c = (p / distance).floor();
        (c.x as i64, c.y as i64, c.z as i64)
    };
    let mut grid: HashMap<_, Vec<usize>> = HashMap::new();
    for (i, p) in points.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(i);
    }
    let mut parent: Vec<usize> = (0..points.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let reach = distance * distance;
    for (i, p) in points.iter().enumerate() {
        let c = cell(*p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(near) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) else { continue };
                    for &j in near {
                        if j > i && points[j].distance_squared(*p) <= reach {
                            let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                            parent[a.max(b)] = a.min(b);
                        }
                    }
                }
            }
        }
    }
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..points.len() {
        let r = root(&mut parent, i);
        members.entry(r).or_default().push(i);
    }
    let mut found: Vec<(usize, Vec<usize>)> = members.into_iter().filter(|(_, m)| m.len() > 1).collect();
    found.sort_by_key(|(r, _)| *r);
    let mut groups = Vec::with_capacity(found.len());
    let mut centres = Vec::with_capacity(found.len());
    for (_, m) in found {
        let sum = m.iter().filter_map(|&i| mesh.position(verts[i])).fold(Vec3::ZERO, |s, p| s + p);
        centres.push(sum / m.len() as f32);
        groups.push(m.into_iter().map(|i| verts[i]).collect());
    }
    Ok((groups, centres))
}
