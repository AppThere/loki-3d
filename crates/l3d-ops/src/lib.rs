//! Edit tools on the editable mesh: extrude, inset, bevel, loop cut, knife, bridge, merge, spin and UV seams.
//!
//! Written so far: [`extrude_faces`]. The rest come later in phase 2 of the plan.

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
    let region: HashSet<FaceId> = faces.iter().copied().collect();
    if region.is_empty() {
        return Err("select faces to extrude".to_owned());
    }
    if region.iter().any(|f| mesh.face_len(*f).is_none()) {
        return Err("the mesh has no such face".to_owned());
    }
    // Keep the caller's order, so the new faces come back in the order asked for.
    let order: Vec<FaceId> = faces
        .iter()
        .copied()
        .filter({
            let mut seen = HashSet::new();
            move |f| seen.insert(*f)
        })
        .collect();

    let sum: Vec3 = order.iter().map(|f| area_normal(mesh, *f)).sum();
    let normal = sum.try_normalize().ok_or("the selected faces point every way, so there is no one way to pull them out")?;

    let corners: Vec<Vec<VertId>> = order.iter().map(|f| mesh.face_verts(*f)).collect();
    // The border, as each edge in the order its region face runs along it, so the side face keeps the mesh facing out.
    let mut border: Vec<(VertId, VertId)> = Vec::new();
    let mut old_edges: HashSet<EdgeId> = HashSet::new();
    for ring in &corners {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let Some(e) = mesh.edge_between(a, b) else { continue };
            old_edges.insert(e);
            let users = mesh.edge_faces(e);
            let inside = users.iter().filter(|u| region.contains(u)).count();
            if users.len() > inside || inside == 1 {
                border.push((a, b));
            }
        }
    }

    let mut twin: HashMap<VertId, VertId> = HashMap::new();
    for ring in &corners {
        for &v in ring {
            if let std::collections::hash_map::Entry::Vacant(slot) = twin.entry(v) {
                let at = mesh.position(v).ok_or("the mesh has no such vertex")?;
                slot.insert(mesh.add_vert(at)?);
            }
        }
    }
    for &f in &order {
        mesh.remove_face(f)?;
    }
    let mut out = Extruded { faces: Vec::with_capacity(order.len()), sides: Vec::with_capacity(border.len()), normal };
    for ring in &corners {
        let moved: Vec<VertId> = ring.iter().filter_map(|v| twin.get(v).copied()).collect();
        out.faces.push(mesh.add_face(&moved)?);
    }
    for (a, b) in border {
        let (a2, b2) = (twin.get(&a).copied().ok_or("lost a vertex")?, twin.get(&b).copied().ok_or("lost a vertex")?);
        out.sides.push(mesh.add_face(&[a, b, b2, a2])?);
    }
    for e in old_edges {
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

/// Face `f`'s normal, twice its area long, by Newell's method, so faces count by their size in a region's normal.
fn area_normal(mesh: &EditMesh, f: FaceId) -> Vec3 {
    let points: Vec<Vec3> = mesh.face_verts(f).into_iter().filter_map(|v| mesh.position(v)).collect();
    points.iter().zip(points.iter().cycle().skip(1)).map(|(p, q)| p.cross(*q)).sum()
}
