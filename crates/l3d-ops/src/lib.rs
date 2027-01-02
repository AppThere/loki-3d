//! Edit tools on the editable mesh: extrude, inset, bevel, loop cut, knife, bridge, merge, spin and UV seams.
//!
//! Written so far: [`extrude_faces`] and [`inset_faces`]. The rest come later in phase 2 of the plan.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use l3d_mesh::{EdgeId, EditMesh, FaceId, VertId};

/// What [`extrude_faces`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct Extruded {
    /// The faces in the places of the ones extruded, which a tool then moves out.
    pub faces: Vec<FaceId>,
    /// The new faces along the region's border, joining the moved faces to the rest of the mesh.
    pub sides: Vec<FaceId>,
    /// The way the region faces on the whole: the unit sum of its faces' area-weighted normals, in the mesh's space.
    pub normal: Vec3,
}

/// What [`inset_faces`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct Inset {
    /// The smaller faces inside the region, in the order of the faces asked for.
    pub faces: Vec<FaceId>,
    /// The rim: a four-sided face along each edge of the region's border, between it and the smaller faces.
    pub rim: Vec<FaceId>,
}

/// Extrudes `faces` as one region: each face is rebuilt on new vertices, in place, and each edge on the region's
/// border gets a four-sided face joining the old vertices to the new. Faces that share an edge stay joined, so the
/// region moves out as one piece. The faces are not moved; the caller moves [`Extruded::faces`] along
/// [`Extruded::normal`] or any other way.
///
/// An edge is on the border when a face outside the region uses it, or when it is the region's only face there (the
/// open edge of a plane). Vertices and edges the old faces leave unused are removed. A region whose faces point every
/// way, such as a whole closed mesh, has no normal and is refused, as are no faces and faces the mesh doesn't have.
/// A refusal found part way leaves the mesh part changed, so tools extrude a copy and keep it only when this succeeds.
pub fn extrude_faces(mesh: &mut EditMesh, faces: &[FaceId]) -> Result<Extruded, String> {
    let region = Region::of(mesh, faces, "select faces to extrude")?;
    let sum: Vec3 = region.order.iter().map(|f| area_normal(mesh, *f)).sum();
    let normal = sum.try_normalize().ok_or("the selected faces point every way, so there is no one way to pull them out")?;
    let split = region.split(mesh)?;
    Ok(Extruded { faces: split.faces, sides: split.sides, normal })
}

/// Insets `faces` as one region by `thickness`, in the mesh's own units: the region is split as
/// [`extrude_faces`] splits it, and the new vertices on its border move in across the faces, so a rim of four-sided
/// faces `thickness` wide runs inside the border and the smaller faces fill the rest. Faces that share an edge stay
/// joined, so only the region's outline is inset.
///
/// At a corner the rim keeps its width along both edges, up to four times `thickness` at the sharpest corners, so a
/// thin point is cut short rather than shot out. A thickness wider than the region folds the smaller faces over;
/// nothing checks for that yet. A region with no border (a whole closed mesh), no faces, faces the mesh doesn't have
/// and a thickness that isn't a positive number are refused. As with [`extrude_faces`], work on a copy.
pub fn inset_faces(mesh: &mut EditMesh, faces: &[FaceId], thickness: f32) -> Result<Inset, String> {
    if !(thickness.is_finite() && thickness > 0.0) {
        return Err("an inset needs a thickness above 0".to_owned());
    }
    let region = Region::of(mesh, faces, "select faces to inset")?;
    if region.border.is_empty() {
        return Err("the selected faces have no edge to inset from, as they close up on themselves".to_owned());
    }
    let split = region.split(mesh)?;

    // Each new border vertex's edges along the border, coming in and going out, in the way the region's faces run.
    let mut ins: HashMap<VertId, Vec<Vec3>> = HashMap::new();
    let mut outs: HashMap<VertId, Vec<Vec3>> = HashMap::new();
    for &(a, b) in &split.border {
        let (Some(pa), Some(pb)) = (mesh.position(a), mesh.position(b)) else { continue };
        let Some(d) = (pb - pa).try_normalize() else { continue };
        outs.entry(a).or_default().push(d);
        ins.entry(b).or_default().push(d);
    }
    let mut moves = Vec::with_capacity(outs.len());
    for (&v, going) in &outs {
        let normal: Vec3 = mesh.vert_faces(v).iter().filter(|f| split.faces.contains(f)).map(|f| area_normal(mesh, *f)).sum();
        let Some(normal) = normal.try_normalize() else { continue };
        let coming = ins.get(&v).map(Vec::as_slice).unwrap_or_default();
        // Left of an edge, seen from the side the faces face, is inside the region.
        let inward: Vec<Vec3> = going.iter().chain(coming).filter_map(|d| normal.cross(*d).try_normalize()).collect();
        let Some(mid) = inward.iter().sum::<Vec3>().try_normalize() else { continue };
        let reach = match (coming, going.as_slice()) {
            ([_], [_]) => inward.iter().map(|i| mid.dot(*i)).fold(1.0_f32, f32::min).max(0.25),
            _ => 1.0,
        };
        let at = mesh.position(v).ok_or("lost a vertex")?;
        moves.push((v, at + mid * (thickness / reach)));
    }
    if moves.iter().any(|(_, p)| !p.is_finite()) {
        return Err("that inset would send the mesh out of reach".to_owned());
    }
    for (v, p) in moves {
        mesh.set_position(v, p)?;
    }
    Ok(Inset { faces: split.faces, rim: split.sides })
}

/// Faces to split off as one region, worked out before anything changes.
struct Region {
    /// The faces, in the caller's order, each once.
    order: Vec<FaceId>,
    /// Each face's corners, in its order.
    corners: Vec<Vec<VertId>>,
    /// The border, as each edge in the order its region face runs along it, so a face built on it keeps the mesh
    /// facing out.
    border: Vec<(VertId, VertId)>,
    /// Every edge of the region's faces, some of which the split leaves unused.
    edges: HashSet<EdgeId>,
}

/// What [`Region::split`] made.
struct Split {
    faces: Vec<FaceId>,
    sides: Vec<FaceId>,
    /// The border again, on the new vertices, in the same order and direction.
    border: Vec<(VertId, VertId)>,
}

impl Region {
    fn of(mesh: &EditMesh, faces: &[FaceId], none: &str) -> Result<Self, String> {
        let mut seen = HashSet::new();
        let order: Vec<FaceId> = faces.iter().copied().filter(|f| seen.insert(*f)).collect();
        if order.is_empty() {
            return Err(none.to_owned());
        }
        if order.iter().any(|f| mesh.face_len(*f).is_none()) {
            return Err("the mesh has no such face".to_owned());
        }
        let corners: Vec<Vec<VertId>> = order.iter().map(|f| mesh.face_verts(*f)).collect();
        let (mut border, mut edges) = (Vec::new(), HashSet::new());
        for ring in &corners {
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let Some(e) = mesh.edge_between(a, b) else { continue };
                edges.insert(e);
                let users = mesh.edge_faces(e);
                let inside = users.iter().filter(|u| seen.contains(u)).count();
                if users.len() > inside || inside == 1 {
                    border.push((a, b));
                }
            }
        }
        Ok(Region { order, corners, border, edges })
    }

    /// Rebuilds each face on new vertices, in place, and joins each border edge to its new copy with a four-sided
    /// face. Vertices and edges the old faces leave unused are removed.
    fn split(self, mesh: &mut EditMesh) -> Result<Split, String> {
        let mut twin: HashMap<VertId, VertId> = HashMap::new();
        for ring in &self.corners {
            for &v in ring {
                if let std::collections::hash_map::Entry::Vacant(slot) = twin.entry(v) {
                    let at = mesh.position(v).ok_or("the mesh has no such vertex")?;
                    slot.insert(mesh.add_vert(at)?);
                }
            }
        }
        let new = |v: &VertId| twin.get(v).copied().ok_or_else(|| "lost a vertex".to_owned());
        for &f in &self.order {
            mesh.remove_face(f)?;
        }
        let mut out = Split { faces: Vec::with_capacity(self.order.len()), sides: Vec::with_capacity(self.border.len()), border: Vec::new() };
        for ring in &self.corners {
            let moved = ring.iter().map(new).collect::<Result<Vec<_>, _>>()?;
            out.faces.push(mesh.add_face(&moved)?);
        }
        for &(a, b) in &self.border {
            let (a2, b2) = (new(&a)?, new(&b)?);
            out.sides.push(mesh.add_face(&[a, b, b2, a2])?);
            out.border.push((a2, b2));
        }
        for e in self.edges {
            if mesh.edge_verts(e).is_some() && mesh.edge_faces(e).is_empty() {
                mesh.remove_edge(e)?;
            }
        }
        for v in twin.into_keys() {
            if mesh.position(v).is_some() && mesh.vert_edges(v).is_empty() {
                mesh.remove_vert(v)?;
            }
        }
        Ok(out)
    }
}

/// Face `f`'s normal, twice its area long, by Newell's method, so faces count by their size in a region's normal.
fn area_normal(mesh: &EditMesh, f: FaceId) -> Vec3 {
    let points: Vec<Vec3> = mesh.face_verts(f).into_iter().filter_map(|v| mesh.position(v)).collect();
    points.iter().zip(points.iter().cycle().skip(1)).map(|(p, q)| p.cross(*q)).sum()
}
