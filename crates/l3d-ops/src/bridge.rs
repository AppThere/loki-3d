//! Bridge: a band of four-sided faces joining two runs of open edges.
//!
//! The selected edges must make two separate runs, both closed loops or both open chains, with as many vertices each.
//! Each vertex of one run is joined to one of the other, choosing the pairing whose shapes match best about their own
//! middles, so two loops a little turned against each other or of different sizes still join without a twist. The
//! new faces turn the same way round as the faces already beside the runs, so the surface keeps one outside.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use l3d_mesh::{EdgeId, EditMesh, FaceId, VertId};

/// What [`bridge_edges`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct Bridged {
    /// The band's new faces, in order along it.
    pub faces: Vec<FaceId>,
}

/// The most vertices a run may have, so matching the two runs stays quick.
pub const MAX_BRIDGE_VERTS: usize = 4096;

const BROKEN: &str = "the mesh's links are broken";

/// Joins the two runs `edges` make with a band of faces. Nothing changes when the edges don't make two runs that
/// can be joined.
pub fn bridge_edges(mesh: &mut EditMesh, edges: &[EdgeId]) -> Result<Bridged, String> {
    let mut seen = HashSet::new();
    let edges: Vec<EdgeId> = edges.iter().copied().filter(|e| seen.insert(*e)).collect();
    let mut next: HashMap<VertId, Vec<VertId>> = HashMap::new();
    for &e in &edges {
        let [a, b] = mesh.edge_verts(e).ok_or(BROKEN)?;
        if mesh.edge_faces(e).len() > 1 {
            return Err("bridge joins open edges, with a face on one side at most; select border edges, or faces to replace".to_owned());
        }
        next.entry(a).or_default().push(b);
        next.entry(b).or_default().push(a);
    }
    if next.values().any(|n| n.len() > 2) {
        return Err("the selected edges branch; bridge needs two runs of edges end to end".to_owned());
    }
    let runs = runs(&next);
    let [a, b] = runs.as_slice() else {
        return Err(format!("bridge needs the selected edges to make two separate runs, not {}", runs.len()));
    };
    let ((a, closed), (b, b_closed)) = (a, b);
    if closed != b_closed {
        return Err("bridge needs two closed loops or two open runs, not one of each".to_owned());
    }
    if a.len() != b.len() {
        return Err(format!("the two runs have {} and {} vertices; bridge needs as many on each", a.len(), b.len()));
    }
    if a.len() > MAX_BRIDGE_VERTS {
        return Err(format!("bridge joins runs of up to {MAX_BRIDGE_VERTS} vertices"));
    }
    let closed = *closed;
    let at = |run: &[VertId]| -> Result<Vec<Vec3>, String> { run.iter().map(|v| mesh.position(*v).ok_or_else(|| BROKEN.to_owned())).collect() };
    let b = matched(&at(a)?, b, &at(b)?, closed);
    let n = a.len();
    let steps = if closed { n } else { n - 1 };
    let mut quads: Vec<[VertId; 4]> = (0..steps)
        .map(|i| {
            let j = (i + 1) % n;
            [a[i], a[j], b[j], b[i]]
        })
        .collect();
    // A face already beside a run goes along its edge one way; the band must go along it the other way.
    let runs_along = |from: VertId, to: VertId| -> Option<bool> {
        let e = mesh.edge_between(from, to)?;
        let f = *mesh.edge_faces(e).first()?;
        let corners = mesh.face_verts(f);
        Some(corners.iter().zip(corners.iter().cycle().skip(1)).any(|(p, q)| (*p, *q) == (from, to)))
    };
    let flip = quads.iter().find_map(|q| runs_along(q[0], q[1]).or_else(|| runs_along(q[3], q[2]).map(|b_way| !b_way)));
    if flip == Some(true) {
        for q in &mut quads {
            q.reverse();
        }
    }
    for i in 0..n {
        if a[i] == b[i] {
            return Err(BROKEN.to_owned());
        }
        if mesh.edge_between(a[i], b[i]).is_some_and(|e| mesh.edge_faces(e).len() > 1) {
            return Err("the runs are already joined by an edge between two faces".to_owned());
        }
    }
    let mut faces = Vec::with_capacity(quads.len());
    for q in quads {
        faces.push(mesh.add_face(&q)?);
    }
    Ok(Bridged { faces })
}

/// The separate runs in `next`, each vertex's neighbours along the selected edges: each run's vertices in order, and
/// whether it closes on itself.
fn runs(next: &HashMap<VertId, Vec<VertId>>) -> Vec<(Vec<VertId>, bool)> {
    let mut done: HashSet<VertId> = HashSet::new();
    let mut out = Vec::new();
    // Open runs first from their ends, so each is walked end to end; what's left are closed loops.
    let mut starts: Vec<VertId> = next.iter().filter(|(_, n)| n.len() == 1).map(|(v, _)| *v).collect();
    starts.extend(next.keys().copied());
    for start in starts {
        if done.contains(&start) {
            continue;
        }
        let mut run = vec![start];
        done.insert(start);
        let mut here = start;
        while let Some(&step) = next.get(&here).and_then(|n| n.iter().find(|v| !done.contains(*v))) {
            run.push(step);
            done.insert(step);
            here = step;
        }
        let closed = run.len() > 2 && next.get(&here).is_some_and(|n| n.contains(&start));
        out.push((run, closed));
    }
    out
}

/// `b` turned and walked whichever way pairs its vertices best with `a`'s: the pairing whose positions about each
/// run's middle differ least.
fn matched(a: &[Vec3], b: &[VertId], b_at: &[Vec3], closed: bool) -> Vec<VertId> {
    let middle = |p: &[Vec3]| p.iter().sum::<Vec3>() / p.len().max(1) as f32;
    let (ma, mb) = (middle(a), middle(b_at));
    let n = b.len();
    let pick = |i: usize, shift: usize, reverse: bool| match (closed, reverse) {
        (true, false) => (shift + i) % n,
        (true, true) => (shift + n - i) % n,
        (false, false) => i,
        (false, true) => n - 1 - i,
    };
    let mut best: Option<(f32, usize, bool)> = None;
    for reverse in [false, true] {
        for shift in 0..if closed { n } else { 1 } {
            let cost: f32 = (0..n).map(|i| ((a[i] - ma) - (b_at[pick(i, shift, reverse)] - mb)).length_squared()).sum();
            if best.is_none_or(|(c, _, _)| cost < c) {
                best = Some((cost, shift, reverse));
            }
        }
    }
    let (_, shift, reverse) = best.unwrap_or((0.0, 0, false));
    (0..n).map(|i| b[pick(i, shift, reverse)]).collect()
}
