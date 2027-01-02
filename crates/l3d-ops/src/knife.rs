//! Knife: a straight cut through faces, along a plane, kept to the part of the plane a test allows.
//!
//! Each edge of the faces to cut that crosses the plane gains a vertex where it crosses, and so does every other face
//! along that edge, so the mesh stays joined. A face to cut with exactly two such points, or corners already on the
//! plane, that aren't neighbours round it is split in two between them.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use l3d_mesh::{EdgeId, EditMesh, FaceId, VertId};

/// What [`knife`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct Knifed {
    /// The new edges across the cut faces.
    pub edges: Vec<EdgeId>,
    /// The new vertices where the cut crossed edges.
    pub verts: Vec<VertId>,
}

const BROKEN: &str = "the mesh's links are broken";

/// Cuts `faces` along the plane through `origin` facing `normal`, where `keep` allows a point of the plane. Nothing
/// changes when the cut would split no face.
pub fn knife(mesh: &mut EditMesh, faces: &[FaceId], origin: Vec3, normal: Vec3, keep: &dyn Fn(Vec3) -> bool) -> Result<Knifed, String> {
    let normal = normal.try_normalize().ok_or("the knife line has no length")?;
    let to_cut: Vec<FaceId> = faces.iter().copied().filter(|f| mesh.face_len(*f).is_some()).collect();
    if to_cut.is_empty() {
        return Err("there are no faces to cut".to_owned());
    }
    let span = mesh.verts().filter_map(|v| mesh.position(v)).fold(0.0f32, |m, p| m.max(p.abs().max_element()));
    let near = 1e-5 * span.max(1.0);
    let side = |p: Vec3| (p - origin).dot(normal);

    // Where the cut crosses each edge of the faces to cut, in the mesh's space.
    let mut crossing: HashMap<EdgeId, Vec3> = HashMap::new();
    let mut crossed: Vec<EdgeId> = Vec::new();
    let mut on_plane: HashSet<VertId> = HashSet::new();
    for &f in &to_cut {
        let corners = mesh.face_verts(f);
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            let (pa, pb) = (mesh.position(a).ok_or(BROKEN)?, mesh.position(b).ok_or(BROKEN)?);
            let (da, db) = (side(pa), side(pb));
            for (v, d, p) in [(a, da, pa), (b, db, pb)] {
                if d.abs() <= near && keep(p) {
                    on_plane.insert(v);
                }
            }
            if (da > near && db < -near) || (da < -near && db > near) {
                let p = pa + (pb - pa) * (da / (da - db));
                let e = mesh.edge_between(a, b).ok_or(BROKEN)?;
                if keep(p) && crossing.insert(e, p).is_none() {
                    crossed.push(e);
                }
            }
        }
    }

    // Plan each changed face before touching the mesh, with the crossings as stand-ins for vertices not made yet.
    #[derive(Clone, Copy, PartialEq)]
    enum Corner {
        Old(VertId),
        New(EdgeId),
    }
    let ring_of = |f: FaceId, crossing: &HashMap<EdgeId, Vec3>| -> Result<Vec<Corner>, String> {
        let corners = mesh.face_verts(f);
        let mut ring = Vec::with_capacity(corners.len() + 2);
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            ring.push(Corner::Old(a));
            let e = mesh.edge_between(a, b).ok_or(BROKEN)?;
            if crossing.contains_key(&e) {
                ring.push(Corner::New(e));
            }
        }
        Ok(ring)
    };
    let mut plans: Vec<(FaceId, Vec<Vec<Corner>>)> = Vec::new();
    let mut cuts: Vec<(Corner, Corner)> = Vec::new();
    let mut used: HashSet<EdgeId> = HashSet::new();
    for &f in &to_cut {
        let ring = ring_of(f, &crossing)?;
        let on: Vec<usize> = (0..ring.len())
            .filter(|&i| match ring[i] {
                Corner::New(_) => true,
                Corner::Old(v) => on_plane.contains(&v),
            })
            .collect();
        let n = ring.len();
        if let [i, j] = on.as_slice()
            && (j - i) > 1
            && (i + n - j) > 1
        {
            let (i, j) = (*i, *j);
            let first: Vec<Corner> = ring[i..=j].to_vec();
            let second: Vec<Corner> = ring[j..].iter().chain(&ring[..=i]).copied().collect();
            for c in [ring[i], ring[j]] {
                if let Corner::New(e) = c {
                    used.insert(e);
                }
            }
            cuts.push((ring[i], ring[j]));
            plans.push((f, vec![first, second]));
        }
    }
    if cuts.is_empty() {
        return Err("the knife line doesn't cross any face from side to side".to_owned());
    }
    // Only crossings a split needs become vertices; a face the cut only grazes stays as it was.
    crossing.retain(|e, _| used.contains(e));
    crossed.retain(|e| used.contains(e));
    // Other faces along a crossed edge gain its new vertex.
    let planned: HashSet<FaceId> = plans.iter().map(|(f, _)| *f).collect();
    let mut others: Vec<FaceId> = Vec::new();
    for e in &crossed {
        for f in mesh.edge_faces(*e) {
            if !planned.contains(&f) && !others.contains(&f) {
                others.push(f);
            }
        }
    }
    for f in others {
        plans.push((f, vec![ring_of(f, &crossing)?]));
    }

    // Make the vertices, swap the faces, and drop the edges the new vertices split.
    let mut made: HashMap<EdgeId, VertId> = HashMap::new();
    let mut out = Knifed { edges: Vec::new(), verts: Vec::new() };
    for &e in &crossed {
        let p = *crossing.get(&e).ok_or(BROKEN)?;
        let v = mesh.add_vert(p)?;
        made.insert(e, v);
        out.verts.push(v);
    }
    let vert = |c: Corner| -> Result<VertId, String> {
        match c {
            Corner::Old(v) => Ok(v),
            Corner::New(e) => made.get(&e).copied().ok_or_else(|| BROKEN.to_owned()),
        }
    };
    for (f, _) in &plans {
        mesh.remove_face(*f)?;
    }
    for e in &crossed {
        mesh.remove_edge(*e)?;
    }
    for (_, rings) in &plans {
        for ring in rings {
            let corners: Vec<VertId> = ring.iter().map(|c| vert(*c)).collect::<Result<_, _>>()?;
            mesh.add_face(&corners)?;
        }
    }
    for (a, b) in cuts {
        out.edges.push(mesh.edge_between(vert(a)?, vert(b)?).ok_or(BROKEN)?);
    }
    Ok(out)
}
