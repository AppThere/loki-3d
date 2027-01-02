//! Edit tools on the editable mesh: extrude, inset, bevel, loop cut, knife, bridge, merge, spin and UV seams.
//!
//! Written so far: [`extrude_faces`], [`inset_faces`], [`loop_cut`], [`bevel_edges`], [`knife`], [`bridge_edges`],
//! [`merge_verts`] and [`unwrap`], which lays the faces out flat along the edges marked as seams
//! ([`EditMesh::set_seam`](l3d_mesh::EditMesh::set_seam)). Spin comes later in phase 2 of the plan.

mod bevel;
mod bridge;
mod knife;
mod merge;
mod uv;

use std::collections::{HashMap, HashSet};

pub use bevel::{Beveled, bevel_edges};
pub use bridge::{Bridged, MAX_BRIDGE_VERTS, bridge_edges};
pub use knife::{Knifed, knife};
pub use merge::{MAX_MERGE_VERTS, Merged, groups_by_distance, merge_verts};
pub use uv::{MAX_UNWRAP_FACES, MAX_UNWRAP_MARGIN, Unwrapped, unwrap};

use glam::Vec3;
use l3d_mesh::{EdgeId, EditMesh, FaceId, VertId};

/// The most cuts [`loop_cut`] makes in one go.
pub const MAX_LOOP_CUTS: u32 = 64;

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

/// What [`loop_cut`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopCut {
    /// The new vertices, along the edges the ring crosses.
    pub verts: Vec<VertId>,
    /// The new edges running round the ring, across its four-sided faces.
    pub edges: Vec<EdgeId>,
    /// Whether the ring closed on itself, rather than stopping at a border or at a face that isn't four-sided.
    pub closed: bool,
}

/// Cuts the ring of four-sided faces that crosses `edge` into `cuts` + 1 strips, evenly spaced. The ring runs from
/// face to face across each face's opposite edge, both ways from `edge`, until it comes back round or reaches a border,
/// a face that isn't four-sided or an edge more than two faces share. A face where it stops keeps its shape and gains
/// the new vertices on its edge, so the mesh stays joined.
///
/// `edge` must have a four-sided face, `cuts` runs from 1 to [`MAX_LOOP_CUTS`], and a ring that crosses one face twice
/// is refused. As with [`extrude_faces`], work on a copy.
pub fn loop_cut(mesh: &mut EditMesh, edge: EdgeId, cuts: u32) -> Result<LoopCut, String> {
    if !(1..=MAX_LOOP_CUTS).contains(&cuts) {
        return Err(format!("a loop cut makes from 1 to {MAX_LOOP_CUTS} cuts, not {cuts}"));
    }
    mesh.edge_verts(edge).ok_or("the mesh has no such edge")?;
    let quad = |f: FaceId| mesh.face_len(f) == Some(4);
    let users = mesh.edge_faces(edge);
    if users.len() > 2 {
        return Err("more than two faces share that edge, so no one ring crosses it".to_owned());
    }
    let starts: Vec<FaceId> = users.into_iter().filter(|f| quad(*f)).collect();
    if starts.is_empty() {
        return Err("no ring of four-sided faces crosses that edge".to_owned());
    }

    // Walk the ring both ways: the edges it crosses and its faces, each face with the edge the walk entered by.
    let mut rungs: Vec<EdgeId> = vec![edge];
    let mut faces: Vec<(FaceId, EdgeId)> = Vec::new();
    let mut closed = false;
    for &first in &starts {
        if closed {
            break;
        }
        let (mut at, mut face) = (edge, first);
        loop {
            if faces.iter().any(|(f, _)| *f == face) {
                return Err("that ring crosses one face twice, so it can't be cut".to_owned());
            }
            let sides = mesh.face_edges(face);
            let i = sides.iter().position(|e| *e == at).ok_or("the mesh's links are broken")?;
            let across = *sides.get((i + 2) % 4).ok_or("the mesh's links are broken")?;
            faces.push((face, at));
            if across == edge {
                closed = true;
                break;
            }
            if rungs.contains(&across) {
                return Err("that ring crosses one face twice, so it can't be cut".to_owned());
            }
            rungs.push(across);
            let users = mesh.edge_faces(across);
            let next = match users.as_slice() {
                [a, b] if *a == face => *b,
                [a, b] if *b == face => *a,
                _ => break,
            };
            if !quad(next) {
                break;
            }
            (at, face) = (across, next);
        }
    }

    // The new vertices on each edge the ring crosses, in order from the edge's first end.
    let mut points: HashMap<EdgeId, (VertId, Vec<VertId>)> = HashMap::new();
    let mut out = LoopCut { verts: Vec::new(), edges: Vec::new(), closed };
    for &e in &rungs {
        let [a, b] = mesh.edge_verts(e).ok_or("the mesh's links are broken")?;
        let (pa, pb) = (mesh.position(a).ok_or("lost a vertex")?, mesh.position(b).ok_or("lost a vertex")?);
        let mut made = Vec::with_capacity(cuts as usize);
        for k in 1..=cuts {
            let v = mesh.add_vert(pa.lerp(pb, k as f32 / (cuts + 1) as f32))?;
            made.push(v);
            out.verts.push(v);
        }
        points.insert(e, (a, made));
    }
    let along = |e: EdgeId, from: VertId| -> Vec<VertId> {
        match points.get(&e) {
            Some((first, made)) if *first == from => made.clone(),
            Some((_, made)) => made.iter().rev().copied().collect(),
            None => Vec::new(),
        }
    };

    // Every face on a crossed edge: the ring's faces split into strips, the others gain the new vertices.
    let ring: HashSet<FaceId> = faces.iter().map(|(f, _)| *f).collect();
    let mut others: Vec<FaceId> = Vec::new();
    for e in &rungs {
        for f in mesh.edge_faces(*e) {
            if !ring.contains(&f) && !others.contains(&f) {
                others.push(f);
            }
        }
    }
    let mut strips: Vec<Vec<VertId>> = Vec::new();
    let mut across: Vec<(VertId, VertId)> = Vec::new();
    for &(face, entered) in &faces {
        let corners = mesh.face_verts(face);
        let sides = mesh.face_edges(face);
        let i = sides.iter().position(|e| *e == entered).ok_or("the mesh's links are broken")?;
        let corner = |k: usize| corners.get((i + k) % 4).copied().ok_or_else(|| "the mesh's links are broken".to_owned());
        let (p0, p1, p2, p3) = (corner(0)?, corner(1)?, corner(2)?, corner(3)?);
        let exit = *sides.get((i + 2) % 4).ok_or("the mesh's links are broken")?;
        let mut near = vec![p0];
        near.extend(along(entered, p0));
        near.push(p1);
        let mut far = vec![p3];
        far.extend(along(exit, p3));
        far.push(p2);
        for (n, f) in near.windows(2).zip(far.windows(2)) {
            if let ([n0, n1], [f0, f1]) = (n, f) {
                strips.push(vec![*n0, *n1, *f1, *f0]);
            }
        }
        across.extend(near.iter().zip(&far).skip(1).take(cuts as usize).map(|(n, f)| (*n, *f)));
    }
    let mut caps: Vec<Vec<VertId>> = Vec::new();
    for &f in &others {
        let corners = mesh.face_verts(f);
        let mut ring = Vec::with_capacity(corners.len() + 2 * cuts as usize);
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            ring.push(a);
            if let Some(e) = mesh.edge_between(a, b) {
                ring.extend(along(e, a));
            }
        }
        caps.push(ring);
    }
    for f in ring.iter().chain(&others) {
        mesh.remove_face(*f)?;
    }
    for e in &rungs {
        if mesh.edge_faces(*e).is_empty() {
            mesh.remove_edge(*e)?;
        }
    }
    for corners in strips.iter().chain(&caps) {
        mesh.add_face(corners)?;
    }
    for (a, b) in across {
        out.edges.push(mesh.edge_between(a, b).ok_or("the mesh's links are broken")?);
    }
    Ok(out)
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
