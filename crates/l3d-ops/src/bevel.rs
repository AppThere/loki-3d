//! Bevel: each selected edge is cut off by a new face, one segment wide.
//!
//! At each end of a bevelled edge the old vertex gives way to new ones. In a face where the bevelled edge meets an edge
//! that isn't bevelled, the new corner slides along that other edge; where it meets another bevelled edge, the new
//! corner sits inside the face, as far from both. The old vertex stays only while an edge that neither is nor meets a
//! bevelled edge still ends there, and then the bevel face takes it in at its end. Any other gap left round a vertex,
//! as at a corner where three bevelled edges meet, is closed by one more face.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use l3d_mesh::{EdgeId, EditMesh, FaceId, VertId};

/// What [`bevel_edges`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct Beveled {
    /// The new faces along the bevelled edges, one each.
    pub faces: Vec<FaceId>,
    /// The faces that close the gaps where bevelled edges meet.
    pub corners: Vec<FaceId>,
}

/// A corner of one face: the vertex, the edge into it and the edge out of it.
struct Corner {
    vert: VertId,
    into: EdgeId,
    out: EdgeId,
}

/// The corners of face `f` in order.
fn corners(mesh: &EditMesh, f: FaceId) -> Result<Vec<Corner>, String> {
    let verts = mesh.face_verts(f);
    let n = verts.len();
    let mut out = Vec::with_capacity(n);
    for (i, &vert) in verts.iter().enumerate() {
        let (prev, next) = (verts[(i + n - 1) % n], verts[(i + 1) % n]);
        let into = mesh.edge_between(prev, vert).ok_or(BROKEN)?;
        let out_edge = mesh.edge_between(vert, next).ok_or(BROKEN)?;
        out.push(Corner { vert, into, out: out_edge });
    }
    Ok(out)
}

const BROKEN: &str = "the mesh's links are broken";

/// Cuts off each of `edges` with a new face `width` wide, measured along the edges it slides on. Every edge must join
/// two faces. A width that would run a new vertex past the end of an edge, or past one coming the other way, is
/// refused. As with the other tools, work on a copy: a refusal part way may leave the mesh half changed.
pub fn bevel_edges(mesh: &mut EditMesh, edges: &[EdgeId], width: f32) -> Result<Beveled, String> {
    if !(width.is_finite() && width > 0.0) {
        return Err("a bevel needs a width above nothing".to_owned());
    }
    let bevelled: HashSet<EdgeId> = edges.iter().copied().collect();
    let mut order: Vec<EdgeId> = Vec::with_capacity(bevelled.len());
    for &e in edges {
        if !order.contains(&e) {
            order.push(e);
        }
    }
    if bevelled.is_empty() {
        return Err("select edges to bevel".to_owned());
    }
    let mut touched: HashSet<VertId> = HashSet::new();
    let mut ends_in_order: Vec<VertId> = Vec::new();
    for &e in &order {
        let ends = mesh.edge_verts(e).ok_or("the mesh has no such edge")?;
        if mesh.edge_faces(e).len() != 2 {
            return Err("bevel works on edges between two faces for now".to_owned());
        }
        for v in ends {
            if touched.insert(v) {
                ends_in_order.push(v);
            }
        }
    }

    // The faces that change: every face with a corner at a vertex the bevel touches.
    let mut changed: Vec<FaceId> = Vec::new();
    for &v in &ends_in_order {
        for f in mesh.vert_faces(v) {
            if !changed.contains(&f) {
                changed.push(f);
            }
        }
    }
    let mut faces: HashMap<FaceId, Vec<Corner>> = HashMap::new();
    for &f in &changed {
        faces.insert(f, corners(mesh, f)?);
    }

    // Which edges a new vertex slides along, from which end, and which old vertices stay.
    let mut slides: HashSet<(VertId, EdgeId)> = HashSet::new();
    for corner in faces.values().flatten() {
        match (bevelled.contains(&corner.into), bevelled.contains(&corner.out)) {
            (true, false) => _ = slides.insert((corner.vert, corner.out)),
            (false, true) => _ = slides.insert((corner.vert, corner.into)),
            _ => {}
        }
    }
    let kept: HashSet<VertId> =
        touched.iter().copied().filter(|v| mesh.vert_edges(*v).iter().any(|e| !bevelled.contains(e) && !slides.contains(&(*v, *e)))).collect();

    // The new vertices: one per slide, and one inside each face where two bevelled edges meet.
    let mut slid: HashMap<(VertId, EdgeId), VertId> = HashMap::new();
    for &(v, e) in &slides {
        let [a, b] = mesh.edge_verts(e).ok_or(BROKEN)?;
        let other = if a == v { b } else { a };
        let (from, to) = (mesh.position(v).ok_or(BROKEN)?, mesh.position(other).ok_or(BROKEN)?);
        let length = from.distance(to);
        let room = if slides.contains(&(other, e)) { length / 2.0 } else { length };
        if width >= room {
            return Err(format!("a bevel {width} wide is too wide for an edge {length:.3} long"));
        }
        slid.insert((v, e), mesh.add_vert(from + (to - from) / length * width)?);
    }
    let mut inside: HashMap<(VertId, FaceId), VertId> = HashMap::new();
    for (&f, corners) in &faces {
        for c in corners.iter().filter(|c| bevelled.contains(&c.into) && bevelled.contains(&c.out)) {
            let at = mesh.position(c.vert).ok_or(BROKEN)?;
            let way = |e: EdgeId| -> Option<Vec3> {
                let [a, b] = mesh.edge_verts(e)?;
                let other = if a == c.vert { b } else { a };
                (mesh.position(other)? - at).try_normalize()
            };
            let (u, w) = (way(c.into).ok_or(BROKEN)?, way(c.out).ok_or(BROKEN)?);
            let sine = u.cross(w).length();
            let point = at + (u + w) * (width / sine);
            if !point.is_finite() || sine <= 1e-4 {
                return Err("two bevelled edges meet in a straight line or fold back, so their corner can't be placed".to_owned());
            }
            inside.insert((c.vert, f), mesh.add_vert(point)?);
        }
    }

    // The new corner of face `f` at vertex `v` beside bevelled edge `e`.
    let point = |v: VertId, f: FaceId, e: EdgeId| -> Result<VertId, String> {
        let c = faces.get(&f).and_then(|cs| cs.iter().find(|c| c.vert == v)).ok_or(BROKEN)?;
        let other = if c.into == e { c.out } else { c.into };
        if bevelled.contains(&other) {
            inside.get(&(v, f)).copied().ok_or_else(|| BROKEN.to_owned())
        } else {
            slid.get(&(v, other)).copied().ok_or_else(|| BROKEN.to_owned())
        }
    };

    // The new corners at the two ends of each bevelled edge must not pass each other along it.
    for &e in &order {
        let [a, b] = mesh.edge_verts(e).ok_or(BROKEN)?;
        let (pa, pb) = (mesh.position(a).ok_or(BROKEN)?, mesh.position(b).ok_or(BROKEN)?);
        let length = pa.distance(pb);
        let way = (pb - pa) / length;
        let mut reach = 0.0;
        for (end, at, along) in [(a, pa, way), (b, pb, -way)] {
            let mut most = 0.0f32;
            for f in mesh.edge_faces(e) {
                let p = mesh.position(point(end, f, e)?).ok_or(BROKEN)?;
                most = most.max((p - at).dot(along));
            }
            reach += most;
        }
        if reach >= length || !reach.is_finite() {
            return Err(format!("a bevel {width} wide is too wide for an edge {length:.3} long"));
        }
    }

    // The changed faces, each old corner at a touched vertex swapped for what takes its place.
    let mut made: Vec<Vec<VertId>> = Vec::new();
    for &f in &changed {
        let corners = faces.get(&f).ok_or(BROKEN)?;
        let mut ring = Vec::with_capacity(corners.len() + 2);
        for c in corners {
            if !touched.contains(&c.vert) {
                ring.push(c.vert);
                continue;
            }
            match (bevelled.contains(&c.into), bevelled.contains(&c.out)) {
                (true, true) => ring.push(*inside.get(&(c.vert, f)).ok_or(BROKEN)?),
                (true, false) => ring.push(*slid.get(&(c.vert, c.out)).ok_or(BROKEN)?),
                (false, true) => ring.push(*slid.get(&(c.vert, c.into)).ok_or(BROKEN)?),
                (false, false) => {
                    ring.extend(slid.get(&(c.vert, c.into)));
                    if kept.contains(&c.vert) {
                        ring.push(c.vert);
                    }
                    ring.extend(slid.get(&(c.vert, c.out)));
                }
            }
        }
        made.push(ring);
    }
    let changed_count = made.len();

    // A face along each bevelled edge, turned against the faces beside it.
    for &e in &order {
        let [a, b] = mesh.edge_verts(e).ok_or(BROKEN)?;
        let beside = mesh.edge_faces(e);
        let (&f1, &f2) = match beside.as_slice() {
            [f1, f2] => (f1, f2),
            _ => return Err(BROKEN.to_owned()),
        };
        // `f1` runs from `v` to `w` along the edge.
        let runs_a_to_b = faces.get(&f1).is_some_and(|cs| cs.iter().any(|c| c.vert == b && c.into == e));
        let (v, w) = if runs_a_to_b { (a, b) } else { (b, a) };
        made.push(vec![point(w, f1, e)?, point(v, f1, e)?, point(v, f2, e)?, point(w, f2, e)?]);
    }

    // The gaps: loops of new or kept vertices whose edges only one new face uses.
    // Each new or kept vertex belongs to the old vertex it came from, and a gap never mixes two.
    let mut origin: HashMap<VertId, VertId> = HashMap::new();
    for (&(v, _), &new) in &slid {
        origin.insert(new, v);
    }
    for (&(v, _), &new) in &inside {
        origin.insert(new, v);
    }
    for &v in &kept {
        origin.insert(v, v);
    }
    let mut halves: HashSet<(VertId, VertId)> = HashSet::new();
    for ring in &made {
        for (i, &a) in ring.iter().enumerate() {
            halves.insert((a, ring[(i + 1) % ring.len()]));
        }
    }
    let mut next: HashMap<VertId, Vec<VertId>> = HashMap::new();
    for &(a, b) in &halves {
        if !halves.contains(&(b, a)) && origin.contains_key(&a) && origin.get(&a) == origin.get(&b) {
            next.entry(b).or_default().push(a);
        }
    }
    // A kept vertex can sit in several gaps, one per bevel ending at it; every other vertex in at most one.
    let mut caps: Vec<Vec<VertId>> = Vec::new();
    let mut used: HashSet<VertId> = HashSet::new();
    let starts: Vec<VertId> = made.iter().flatten().copied().filter(|v| next.contains_key(v) && !kept.contains(v)).collect();
    for start in starts {
        if used.contains(&start) {
            continue;
        }
        let mut ring = vec![start];
        if close_gap(&next, &kept, &mut ring) && ring.len() >= 3 {
            used.extend(ring.iter().copied().filter(|v| !kept.contains(v)));
            caps.push(ring);
        }
    }

    // A gap of three corners at a kept vertex lies against one bevel face's end, as where the edge straight on from a
    // bevelled edge carries on: the bevel face takes the vertex in place of a thin face of its own.
    caps.retain(|cap| {
        let [x, y, z] = cap.as_slice() else { return true };
        let (k, p, q) = if kept.contains(x) {
            (*x, *y, *z)
        } else if kept.contains(y) {
            (*y, *z, *x)
        } else if kept.contains(z) {
            (*z, *x, *y)
        } else {
            return true;
        };
        // The cap runs k, p, q, so the bevel face runs q to p; put k between them.
        for face in made.iter_mut().skip(changed_count) {
            let n = face.len();
            if let Some(i) = (0..n).find(|&i| face[i] == q && face[(i + 1) % n] == p) {
                face.insert(i + 1, k);
                return false;
            }
        }
        true
    });

    // Swap the old faces for the new ones.
    for &f in &changed {
        mesh.remove_face(f)?;
    }
    for &v in touched.difference(&kept) {
        mesh.remove_vert(v)?;
    }
    for &e in &bevelled {
        if mesh.edge_verts(e).is_some() {
            mesh.remove_edge(e)?;
        }
    }
    let mut out = Beveled { faces: Vec::new(), corners: Vec::new() };
    for (i, ring) in made.iter().enumerate() {
        let f = mesh.add_face(ring)?;
        if i >= changed_count {
            out.faces.push(f);
        }
    }
    for ring in &caps {
        out.corners.push(mesh.add_face(ring)?);
    }
    // An old edge that a kept vertex slid off now has no faces: the new vertex took its place.
    for &(v, e) in &slides {
        if kept.contains(&v) && mesh.edge_verts(e).is_some() && mesh.edge_faces(e).is_empty() {
            mesh.remove_edge(e)?;
        }
    }
    Ok(out)
}

/// Follows a gap from the last vertex of `ring` back to its first, trying each way on at a kept vertex, which other gaps
/// share. Leaves the whole loop in `ring` when it closes.
fn close_gap(next: &HashMap<VertId, Vec<VertId>>, kept: &HashSet<VertId>, ring: &mut Vec<VertId>) -> bool {
    let (Some(&start), Some(&at)) = (ring.first(), ring.last()) else { return false };
    let ways = next.get(&at).map(Vec::as_slice).unwrap_or_default();
    if ways.len() > 1 && !kept.contains(&at) {
        return false;
    }
    for &to in ways {
        if to == start {
            return true;
        }
        if ring.contains(&to) || ring.len() > next.len() {
            continue;
        }
        ring.push(to);
        if close_gap(next, kept, ring) {
            return true;
        }
        ring.pop();
    }
    false
}
