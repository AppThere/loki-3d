//! The editable mesh: vertices, edges and faces of any number of sides, with the links edit tools walk.
//!
//! The structure follows the radial-edge idea from the published literature (Weiler's papers on non-manifold
//! boundary representation): each corner of a face is a *loop* that knows its face, its vertex and the edge to the
//! next corner.
//!
//! - Around a face, its loops form a cycle (`next`, `prev`).
//! - Around an edge, the loops of every face that uses it form the *radial* cycle, so an edge can have no face (a
//!   loose edge), one (a border), two (a surface) or more (a fin where several faces meet).
//! - Around a vertex, its edges form the *disk* cycle, so the edges and faces at a vertex are a walk away.
//!
//! Elements live in [`SlotMap`] arenas: an id stays valid while its element exists, and an id of a deleted element
//! is never confused with a new one. Every call that takes an id checks it, so a stale id is an error or `None`,
//! never a crash.

use std::collections::HashSet;

use glam::{Vec2, Vec3};
use slotmap::{SlotMap, new_key_type};

use crate::TriMesh;

new_key_type! {
    /// A vertex of an [`EditMesh`].
    pub struct VertId;
    /// An edge of an [`EditMesh`].
    pub struct EdgeId;
    /// A face of an [`EditMesh`].
    pub struct FaceId;
    /// A corner of a face: private, since tools work with vertices, edges and faces.
    struct LoopId;
}

#[derive(Clone, Debug)]
struct Vert {
    position: Vec3,
    /// One edge of the vertex's disk cycle, or `None` for a vertex with no edges.
    edge: Option<EdgeId>,
}

/// An edge's place in the disk cycle of one of its two vertices.
#[derive(Clone, Copy, Debug)]
struct Disk {
    prev: EdgeId,
    next: EdgeId,
}

#[derive(Clone, Debug)]
struct Edge {
    verts: [VertId; 2],
    /// `disk[i]` is the edge's place in the disk cycle of `verts[i]`.
    disk: [Disk; 2],
    /// One loop of the edge's radial cycle, or `None` for an edge with no face.
    radial: Option<LoopId>,
    /// Whether the edge is a UV seam, where an unwrap cuts the surface open.
    seam: bool,
}

#[derive(Clone, Debug)]
struct Loop {
    vert: VertId,
    /// The edge from this corner's vertex to the next corner's.
    edge: EdgeId,
    face: FaceId,
    next: LoopId,
    prev: LoopId,
    radial_next: LoopId,
    radial_prev: LoopId,
    /// Where the corner sits on the texture, when the face has been unwrapped.
    uv: Option<Vec2>,
}

#[derive(Clone, Debug)]
struct Face {
    first: LoopId,
    len: usize,
}

/// A mesh as plain polygons, with what is marked on them: see [`EditMesh::to_polygon_data`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PolygonData {
    pub points: Vec<Vec3>,
    /// Each face's corners as indices into `points`, in order, counter-clockwise seen from the side it faces.
    pub faces: Vec<Vec<u32>>,
    /// The edges marked as UV seams, each as the indices of its two points.
    pub seams: Vec<[u32; 2]>,
    /// Each face's corners' texture places, in the order of `faces`; `None` for a corner with none, and empty when no
    /// corner of the mesh has one.
    pub uvs: Vec<Vec<Option<Vec2>>>,
}

/// A mesh to edit: see the [module](self) for how it is linked.
#[derive(Clone, Debug, Default)]
pub struct EditMesh {
    verts: SlotMap<VertId, Vert>,
    edges: SlotMap<EdgeId, Edge>,
    loops: SlotMap<LoopId, Loop>,
    faces: SlotMap<FaceId, Face>,
}

impl EditMesh {
    /// An empty mesh.
    pub fn new() -> Self {
        Self::default()
    }

    /// A mesh from `positions` and `polygons`, each polygon its corners' indices into `positions` in order,
    /// counter-clockwise seen from the side it faces. A bad position or polygon is refused, naming which.
    pub fn from_polygons(positions: &[Vec3], polygons: &[Vec<u32>]) -> Result<Self, String> {
        let mut mesh = Self::new();
        let mut ids = Vec::with_capacity(positions.len());
        for (i, p) in positions.iter().enumerate() {
            ids.push(mesh.add_vert(*p).map_err(|e| format!("point {i}: {e}"))?);
        }
        for (i, polygon) in polygons.iter().enumerate() {
            let corners = polygon
                .iter()
                .map(|&c| ids.get(c as usize).copied().ok_or_else(|| format!("polygon {i} names point {c}, and there are {}", ids.len())))
                .collect::<Result<Vec<_>, _>>()?;
            mesh.add_face(&corners).map_err(|e| format!("polygon {i}: {e}"))?;
        }
        Ok(mesh)
    }

    /// A mesh from a triangle mesh, sharing the vertices its triangles share. Triangles that can't be faces (two
    /// corners on one vertex, or the same three vertices as an earlier triangle) are left out, and their number is
    /// answered with the mesh. A point that isn't a number or an index out of range is refused.
    pub fn from_tri_mesh(mesh: &TriMesh) -> Result<(Self, usize), String> {
        let mut out = Self::new();
        let mut ids = Vec::with_capacity(mesh.positions.len());
        for (i, p) in mesh.positions.iter().enumerate() {
            ids.push(out.add_vert(*p).map_err(|e| format!("point {i}: {e}"))?);
        }
        let mut skipped = 0;
        for (i, t) in mesh.indices.chunks(3).enumerate() {
            if t.len() < 3 {
                skipped += 1;
                continue;
            }
            let corners = t
                .iter()
                .map(|&c| ids.get(c as usize).copied().ok_or_else(|| format!("triangle {i} names point {c}, and there are {}", ids.len())))
                .collect::<Result<Vec<_>, _>>()?;
            if out.add_face(&corners).is_err() {
                skipped += 1;
            }
        }
        Ok((out, skipped))
    }

    /// Builds the mesh from triangles like [`from_tri_mesh`](Self::from_tri_mesh), but first joins the points that sit
    /// at exactly the same place. Files split a vertex wherever its normal or texture coordinates change, and edit
    /// tools need the surface whole, so this is how a mesh read from a file is opened for editing.
    pub fn from_tri_mesh_welded(mesh: &TriMesh) -> Result<(Self, usize), String> {
        let mut first: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
        let mut positions = Vec::new();
        let mut remap = Vec::with_capacity(mesh.positions.len());
        for p in &mesh.positions {
            // +0 and −0 are the same place.
            let key = (*p + Vec3::ZERO).to_array().map(f32::to_bits);
            let index = *first.entry(key).or_insert_with(|| {
                positions.push(*p);
                positions.len() as u32 - 1
            });
            remap.push(index);
        }
        let indices = mesh.indices.iter().map(|&i| remap.get(i as usize).copied().unwrap_or(u32::MAX)).collect();
        Self::from_tri_mesh(&TriMesh { positions, normals: Vec::new(), indices })
    }

    /// How many vertices the mesh has.
    pub fn vert_count(&self) -> usize {
        self.verts.len()
    }

    /// How many edges the mesh has.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// How many faces the mesh has.
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Every vertex, in no set order.
    pub fn verts(&self) -> impl Iterator<Item = VertId> + '_ {
        self.verts.keys()
    }

    /// Every edge, in no set order.
    pub fn edges(&self) -> impl Iterator<Item = EdgeId> + '_ {
        self.edges.keys()
    }

    /// Every face, in no set order.
    pub fn faces(&self) -> impl Iterator<Item = FaceId> + '_ {
        self.faces.keys()
    }

    /// Where vertex `v` is, or `None` when there is no such vertex.
    pub fn position(&self, v: VertId) -> Option<Vec3> {
        self.verts.get(v).map(|v| v.position)
    }

    /// Moves vertex `v` to `to`. A point that isn't a number, or a vertex that doesn't exist, is refused.
    pub fn set_position(&mut self, v: VertId, to: Vec3) -> Result<(), String> {
        if !to.is_finite() {
            return Err(format!("a point must be three numbers, not {to}"));
        }
        self.verts.get_mut(v).ok_or("there is no such vertex")?.position = to;
        Ok(())
    }

    /// A new vertex at `at`, on no edge yet.
    pub fn add_vert(&mut self, at: Vec3) -> Result<VertId, String> {
        if !at.is_finite() {
            return Err(format!("a point must be three numbers, not {at}"));
        }
        Ok(self.verts.insert(Vert { position: at, edge: None }))
    }

    /// The edge between `a` and `b`, or `None` when they have none (or either doesn't exist).
    pub fn edge_between(&self, a: VertId, b: VertId) -> Option<EdgeId> {
        self.vert_edges(a).into_iter().find(|&e| self.edges.get(e).is_some_and(|edge| edge.verts.contains(&b) && a != b))
    }

    /// The edge between `a` and `b`: the one there is, or a new one.
    pub fn add_edge(&mut self, a: VertId, b: VertId) -> Result<EdgeId, String> {
        if a == b {
            return Err("an edge needs two different vertices".to_owned());
        }
        if !self.verts.contains_key(a) || !self.verts.contains_key(b) {
            return Err("there is no such vertex".to_owned());
        }
        if let Some(e) = self.edge_between(a, b) {
            return Ok(e);
        }
        let e = self.edges.insert_with_key(|k| Edge { verts: [a, b], disk: [Disk { prev: k, next: k }; 2], radial: None, seam: false });
        self.disk_insert(e, 0);
        self.disk_insert(e, 1);
        Ok(e)
    }

    /// A new face through `corners` in order, counter-clockwise seen from the side it faces; the edges it needs are
    /// made. Fewer than three corners, a vertex twice, a missing vertex, or the same vertices as a face already on
    /// those edges are refused.
    pub fn add_face(&mut self, corners: &[VertId]) -> Result<FaceId, String> {
        if corners.len() < 3 {
            return Err(format!("a face needs at least three corners, not {}", corners.len()));
        }
        let mut seen = HashSet::with_capacity(corners.len());
        for &v in corners {
            if !self.verts.contains_key(v) {
                return Err("there is no such vertex".to_owned());
            }
            if !seen.insert(v) {
                return Err("a face can't pass through the same vertex twice".to_owned());
            }
        }
        if let (Some(&a), Some(&b)) = (corners.first(), corners.get(1))
            && let Some(e) = self.edge_between(a, b)
            && self.edge_faces(e).into_iter().any(|f| self.face_len(f) == Some(corners.len()) && self.face_verts(f).iter().all(|v| seen.contains(v)))
        {
            return Err("there is already a face through those vertices".to_owned());
        }
        let n = corners.len();
        let mut edges = Vec::with_capacity(n);
        for i in 0..n {
            edges.push(self.add_edge(corners[i], corners[(i + 1) % n])?);
        }
        let f = self.faces.insert(Face { first: LoopId::default(), len: n });
        let loops: Vec<LoopId> = corners
            .iter()
            .zip(&edges)
            .map(|(&vert, &edge)| {
                self.loops.insert_with_key(|k| Loop { vert, edge, face: f, next: k, prev: k, radial_next: k, radial_prev: k, uv: None })
            })
            .collect();
        for i in 0..n {
            let (l, next, prev) = (loops[i], loops[(i + 1) % n], loops[(i + n - 1) % n]);
            if let Some(corner) = self.loops.get_mut(l) {
                corner.next = next;
                corner.prev = prev;
            }
            self.radial_insert(l);
        }
        if let Some(face) = self.faces.get_mut(f) {
            face.first = loops[0];
        }
        Ok(f)
    }

    /// Deletes face `f`, keeping its edges and vertices.
    pub fn remove_face(&mut self, f: FaceId) -> Result<(), String> {
        let loops = self.face_loops(f).ok_or("there is no such face")?;
        for l in loops {
            self.radial_remove(l);
            self.loops.remove(l);
        }
        self.faces.remove(f);
        Ok(())
    }

    /// Deletes edge `e` and every face that uses it, keeping its vertices.
    pub fn remove_edge(&mut self, e: EdgeId) -> Result<(), String> {
        if !self.edges.contains_key(e) {
            return Err("there is no such edge".to_owned());
        }
        for f in self.edge_faces(e) {
            self.remove_face(f)?;
        }
        self.disk_remove(e, 0);
        self.disk_remove(e, 1);
        self.edges.remove(e);
        Ok(())
    }

    /// Deletes vertex `v` and every edge and face that uses it.
    pub fn remove_vert(&mut self, v: VertId) -> Result<(), String> {
        if !self.verts.contains_key(v) {
            return Err("there is no such vertex".to_owned());
        }
        for e in self.vert_edges(v) {
            self.remove_edge(e)?;
        }
        self.verts.remove(v);
        Ok(())
    }

    /// The two ends of edge `e`.
    pub fn edge_verts(&self, e: EdgeId) -> Option<[VertId; 2]> {
        self.edges.get(e).map(|e| e.verts)
    }

    /// The edges at vertex `v`, around its disk cycle; empty for a missing or loose vertex.
    pub fn vert_edges(&self, v: VertId) -> Vec<EdgeId> {
        let mut out = Vec::new();
        let Some(first) = self.verts.get(v).and_then(|v| v.edge) else { return out };
        let mut e = first;
        // The walk is bounded, so links that went wrong can't loop for ever.
        while out.len() <= self.edges.len() {
            out.push(e);
            match self.disk(e, v) {
                Some(d) if d.next != first => e = d.next,
                _ => break,
            }
        }
        out
    }

    /// The faces that use edge `e`, around its radial cycle: none for a loose edge, one on a border, two on a surface.
    pub fn edge_faces(&self, e: EdgeId) -> Vec<FaceId> {
        self.edge_loops(e).into_iter().filter_map(|l| self.loops.get(l).map(|l| l.face)).collect()
    }

    /// The faces at vertex `v`, each once.
    pub fn vert_faces(&self, v: VertId) -> Vec<FaceId> {
        let mut seen = HashSet::new();
        self.vert_edges(v).into_iter().flat_map(|e| self.edge_faces(e)).filter(|f| seen.insert(*f)).collect()
    }

    /// The corners of face `f` in order; empty for a missing face.
    pub fn face_verts(&self, f: FaceId) -> Vec<VertId> {
        self.face_loops(f).unwrap_or_default().into_iter().filter_map(|l| self.loops.get(l).map(|l| l.vert)).collect()
    }

    /// The edges of face `f` in order, each from a corner to the next; empty for a missing face.
    pub fn face_edges(&self, f: FaceId) -> Vec<EdgeId> {
        self.face_loops(f).unwrap_or_default().into_iter().filter_map(|l| self.loops.get(l).map(|l| l.edge)).collect()
    }

    /// How many corners face `f` has.
    pub fn face_len(&self, f: FaceId) -> Option<usize> {
        self.faces.get(f).map(|f| f.len)
    }

    /// The unit normal of face `f`, by Newell's method, so it holds for a face that isn't quite flat; `None` for a
    /// missing face or one with no area.
    pub fn face_normal(&self, f: FaceId) -> Option<Vec3> {
        let points = self.face_points(f);
        newell(&points).try_normalize()
    }

    /// The average of face `f`'s corners.
    pub fn face_center(&self, f: FaceId) -> Option<Vec3> {
        let points = self.face_points(f);
        (!points.is_empty()).then(|| points.iter().sum::<Vec3>() / points.len() as f32)
    }

    /// The mesh as plain polygons: its points, and each face's corners as indices into them, for files and for
    /// [`from_polygons`](Self::from_polygons) to build again. Vertices on no face are kept; loose edges are not.
    pub fn to_polygons(&self) -> (Vec<Vec3>, Vec<Vec<u32>>) {
        let mut index = slotmap::SecondaryMap::with_capacity(self.verts.len());
        let mut points = Vec::with_capacity(self.verts.len());
        for (v, vert) in &self.verts {
            index.insert(v, points.len() as u32);
            points.push(vert.position);
        }
        let faces = self.faces.keys().map(|f| self.face_verts(f).into_iter().filter_map(|v| index.get(v).copied()).collect()).collect();
        (points, faces)
    }

    /// The mesh as triangles to draw, each face flat-shaded with its own normal, and the face each triangle came
    /// from. A face with more than three sides is cut into triangles by ear clipping, so a concave face keeps its shape.
    pub fn to_tri_mesh(&self) -> (TriMesh, Vec<FaceId>) {
        let mut out = TriMesh::default();
        let mut from = Vec::new();
        for f in self.faces.keys() {
            let points = self.face_points(f);
            let normal = newell(&points).try_normalize().unwrap_or(Vec3::Z);
            let base = out.positions.len() as u32;
            for p in &points {
                out.positions.push(*p);
                out.normals.push(normal);
            }
            for [a, b, c] in triangulate(&points, normal) {
                out.indices.extend([base + a, base + b, base + c]);
                from.push(f);
            }
        }
        (out, from)
    }

    /// Face `f` cut into triangles, as the points of each, counter-clockwise seen from the side the face faces; empty
    /// for a missing face.
    pub fn face_triangles(&self, f: FaceId) -> Vec<[Vec3; 3]> {
        let points = self.face_points(f);
        let normal = newell(&points).try_normalize().unwrap_or(Vec3::Z);
        triangulate(&points, normal)
            .into_iter()
            .filter_map(|[a, b, c]| Some([*points.get(a as usize)?, *points.get(b as usize)?, *points.get(c as usize)?]))
            .collect()
    }

    /// Whether edge `e` is a UV seam; `false` for a missing edge.
    pub fn is_seam(&self, e: EdgeId) -> bool {
        self.edges.get(e).is_some_and(|e| e.seam)
    }

    /// Marks edge `e` as a UV seam, where an unwrap cuts the surface open, or clears the mark. A new edge is no seam.
    pub fn set_seam(&mut self, e: EdgeId, seam: bool) -> Result<(), String> {
        self.edges.get_mut(e).ok_or("there is no such edge")?.seam = seam;
        Ok(())
    }

    /// How many edges are UV seams.
    pub fn seam_count(&self) -> usize {
        self.edges.values().filter(|e| e.seam).count()
    }

    /// Where each corner of face `f` sits on the texture, in the order of [`face_verts`](Self::face_verts); `None`
    /// for a missing face or one with a corner that has no place yet. A face a tool makes has none until the mesh is
    /// unwrapped again.
    pub fn face_uvs(&self, f: FaceId) -> Option<Vec<Vec2>> {
        self.face_loops(f)?.into_iter().map(|l| self.loops.get(l)?.uv).collect()
    }

    /// Sets where each corner of face `f` sits on the texture, in the order of [`face_verts`](Self::face_verts). A
    /// count that isn't the face's, a place that isn't two numbers, or a missing face is refused.
    pub fn set_face_uvs(&mut self, f: FaceId, uvs: &[Vec2]) -> Result<(), String> {
        let loops = self.face_loops(f).ok_or("there is no such face")?;
        if loops.len() != uvs.len() {
            return Err(format!("a face with {} corners needs {} texture places, not {}", loops.len(), loops.len(), uvs.len()));
        }
        if let Some(bad) = uvs.iter().find(|uv| !uv.is_finite()) {
            return Err(format!("a texture place must be two numbers, not {bad}"));
        }
        for (l, uv) in loops.into_iter().zip(uvs) {
            if let Some(corner) = self.loops.get_mut(l) {
                corner.uv = Some(*uv);
            }
        }
        Ok(())
    }

    /// How many faces have a texture place at every corner.
    pub fn uv_face_count(&self) -> usize {
        self.faces.keys().filter(|f| self.face_uvs(*f).is_some()).count()
    }

    /// Face `f` cut into triangles as [`face_triangles`](Self::face_triangles) cuts it, each as three indices into
    /// the face's corners; empty for a missing face.
    pub fn face_triangle_corners(&self, f: FaceId) -> Vec<[usize; 3]> {
        let points = self.face_points(f);
        let normal = newell(&points).try_normalize().unwrap_or(Vec3::Z);
        triangulate(&points, normal).into_iter().map(|t| t.map(|i| i as usize)).collect()
    }

    /// The mesh as plain polygons with what is marked on them: [`to_polygons`](Self::to_polygons)'s points and faces,
    /// the seams, and each corner's texture place, for files and for
    /// [`from_polygon_data`](Self::from_polygon_data) to build again.
    pub fn to_polygon_data(&self) -> PolygonData {
        let mut index = slotmap::SecondaryMap::with_capacity(self.verts.len());
        let mut points = Vec::with_capacity(self.verts.len());
        for (v, vert) in &self.verts {
            index.insert(v, points.len() as u32);
            points.push(vert.position);
        }
        let mut faces = Vec::with_capacity(self.faces.len());
        let mut uvs = Vec::new();
        let any_uv = self.loops.values().any(|l| l.uv.is_some());
        for f in self.faces.keys() {
            let loops = self.face_loops(f).unwrap_or_default();
            let corners: Vec<&Loop> = loops.iter().filter_map(|l| self.loops.get(*l)).filter(|l| index.contains_key(l.vert)).collect();
            faces.push(corners.iter().filter_map(|l| index.get(l.vert).copied()).collect());
            if any_uv {
                uvs.push(corners.iter().map(|l| l.uv).collect());
            }
        }
        let seams = self.edges.values().filter(|e| e.seam).filter_map(|e| Some([*index.get(e.verts[0])?, *index.get(e.verts[1])?])).collect();
        PolygonData { points, faces, seams, uvs }
    }

    /// A mesh from [`PolygonData`], as [`from_polygons`](Self::from_polygons) builds it, with its seams and texture
    /// places. A seam between points no face or edge joins, or texture places that don't match the faces' corners,
    /// are refused.
    pub fn from_polygon_data(data: &PolygonData) -> Result<Self, String> {
        let mut mesh = Self::new();
        let mut ids = Vec::with_capacity(data.points.len());
        for (i, p) in data.points.iter().enumerate() {
            ids.push(mesh.add_vert(*p).map_err(|e| format!("point {i}: {e}"))?);
        }
        if !data.uvs.is_empty() && data.uvs.len() != data.faces.len() {
            return Err(format!("there are texture places for {} polygons and {} polygons", data.uvs.len(), data.faces.len()));
        }
        for (i, polygon) in data.faces.iter().enumerate() {
            let corners = polygon
                .iter()
                .map(|&c| ids.get(c as usize).copied().ok_or_else(|| format!("polygon {i} names point {c}, and there are {}", ids.len())))
                .collect::<Result<Vec<_>, _>>()?;
            let f = mesh.add_face(&corners).map_err(|e| format!("polygon {i}: {e}"))?;
            if let Some(uvs) = data.uvs.get(i) {
                if uvs.len() != corners.len() {
                    return Err(format!("polygon {i} has {} corners and {} texture places", corners.len(), uvs.len()));
                }
                let loops = mesh.face_loops(f).unwrap_or_default();
                for (l, uv) in loops.into_iter().zip(uvs) {
                    if let Some(uv) = uv.filter(|uv| uv.is_finite())
                        && let Some(corner) = mesh.loops.get_mut(l)
                    {
                        corner.uv = Some(uv);
                    }
                }
            }
        }
        for (i, [a, b]) in data.seams.iter().enumerate() {
            let (a, b) = (ids.get(*a as usize).copied(), ids.get(*b as usize).copied());
            let e = a.zip(b).and_then(|(a, b)| mesh.edge_between(a, b)).ok_or_else(|| format!("seam {i} isn't on an edge"))?;
            mesh.set_seam(e, true)?;
        }
        Ok(mesh)
    }

    /// Checks every link: each element names elements that exist, and each cycle closes and holds what it should.
    /// For tests and for checking a tool's work; a mesh built only through these calls always passes.
    pub fn validate(&self) -> Result<(), String> {
        for (v, vert) in &self.verts {
            for e in self.vert_edges(v) {
                if !self.edges.get(e).is_some_and(|edge| edge.verts.contains(&v)) {
                    return Err("a vertex's disk holds an edge that isn't at the vertex".to_owned());
                }
            }
            if vert.edge.is_some() && self.vert_edges(v).len() > self.edges.len() {
                return Err("a vertex's disk doesn't close".to_owned());
            }
        }
        for (e, edge) in &self.edges {
            for (i, &v) in edge.verts.iter().enumerate() {
                if !self.verts.contains_key(v) {
                    return Err("an edge names a vertex that doesn't exist".to_owned());
                }
                if !self.vert_edges(v).contains(&e) {
                    return Err("an edge is missing from a vertex's disk".to_owned());
                }
                let d = edge.disk[i];
                if self.disk(d.next, v).map(|n| n.prev) != Some(e) || self.disk(d.prev, v).map(|p| p.next) != Some(e) {
                    return Err("a disk cycle's links don't match both ways".to_owned());
                }
            }
            if edge.verts[0] == edge.verts[1] {
                return Err("an edge joins a vertex to itself".to_owned());
            }
            for l in self.edge_loops(e) {
                let Some(corner) = self.loops.get(l) else { return Err("an edge's radial cycle holds a missing corner".to_owned()) };
                if corner.edge != e {
                    return Err("an edge's radial cycle holds another edge's corner".to_owned());
                }
                if self.loops.get(corner.radial_next).map(|n| n.radial_prev) != Some(l) {
                    return Err("a radial cycle's links don't match both ways".to_owned());
                }
            }
        }
        for (f, face) in &self.faces {
            let loops = self.face_loops(f).ok_or("a face's corners don't close")?;
            if loops.len() != face.len || face.len < 3 {
                return Err(format!("a face says it has {} corners and has {}", face.len, loops.len()));
            }
            for &l in &loops {
                let corner = self.loops.get(l).ok_or("a face holds a missing corner")?;
                let next = self.loops.get(corner.next).ok_or("a corner's next is missing")?;
                if corner.face != f || next.prev != l {
                    return Err("a face's corners don't link both ways".to_owned());
                }
                let ends = self.edge_verts(corner.edge).ok_or("a corner names a missing edge")?;
                if !(ends.contains(&corner.vert) && ends.contains(&next.vert)) {
                    return Err("a corner's edge doesn't join it to the next corner".to_owned());
                }
                if !self.edge_loops(corner.edge).contains(&l) {
                    return Err("a corner is missing from its edge's radial cycle".to_owned());
                }
            }
        }
        let corners: usize = self.faces.values().map(|f| f.len).sum();
        if corners != self.loops.len() {
            return Err("a corner belongs to no face".to_owned());
        }
        Ok(())
    }

    fn face_points(&self, f: FaceId) -> Vec<Vec3> {
        self.face_verts(f).into_iter().filter_map(|v| self.position(v)).collect()
    }

    /// The corners of face `f` in order, or `None` for a missing face or one whose cycle doesn't close.
    fn face_loops(&self, f: FaceId) -> Option<Vec<LoopId>> {
        let face = self.faces.get(f)?;
        let mut out = Vec::with_capacity(face.len);
        let mut l = face.first;
        loop {
            out.push(l);
            l = self.loops.get(l)?.next;
            if l == face.first {
                return Some(out);
            }
            if out.len() > face.len {
                return None;
            }
        }
    }

    fn edge_loops(&self, e: EdgeId) -> Vec<LoopId> {
        let mut out = Vec::new();
        let Some(first) = self.edges.get(e).and_then(|e| e.radial) else { return out };
        let mut l = first;
        while out.len() <= self.loops.len() {
            out.push(l);
            match self.loops.get(l) {
                Some(corner) if corner.radial_next != first => l = corner.radial_next,
                _ => break,
            }
        }
        out
    }

    /// Edge `e`'s place in the disk cycle of its end `v`.
    fn disk(&self, e: EdgeId, v: VertId) -> Option<Disk> {
        let edge = self.edges.get(e)?;
        edge.verts.iter().position(|&x| x == v).map(|i| edge.disk[i])
    }

    fn disk_mut(&mut self, e: EdgeId, v: VertId) -> Option<&mut Disk> {
        let edge = self.edges.get_mut(e)?;
        let i = edge.verts.iter().position(|&x| x == v)?;
        edge.disk.get_mut(i)
    }

    /// Puts edge `e` into the disk cycle of its end `side`.
    fn disk_insert(&mut self, e: EdgeId, side: usize) {
        let Some(v) = self.edges.get(e).and_then(|edge| edge.verts.get(side).copied()) else { return };
        let Some(first) = self.verts.get(v).and_then(|v| v.edge) else {
            if let Some(vert) = self.verts.get_mut(v) {
                vert.edge = Some(e);
            }
            return;
        };
        let Some(next) = self.disk(first, v).map(|d| d.next) else { return };
        if let Some(d) = self.disk_mut(e, v) {
            *d = Disk { prev: first, next };
        }
        if let Some(d) = self.disk_mut(first, v) {
            d.next = e;
        }
        if let Some(d) = self.disk_mut(next, v) {
            d.prev = e;
        }
    }

    /// Takes edge `e` out of the disk cycle of its end `side`.
    fn disk_remove(&mut self, e: EdgeId, side: usize) {
        let Some(v) = self.edges.get(e).and_then(|edge| edge.verts.get(side).copied()) else { return };
        let Some(Disk { prev, next }) = self.disk(e, v) else { return };
        if next == e {
            if let Some(vert) = self.verts.get_mut(v) {
                vert.edge = None;
            }
            return;
        }
        if let Some(d) = self.disk_mut(prev, v) {
            d.next = next;
        }
        if let Some(d) = self.disk_mut(next, v) {
            d.prev = prev;
        }
        if let Some(vert) = self.verts.get_mut(v)
            && vert.edge == Some(e)
        {
            vert.edge = Some(next);
        }
    }

    /// Puts corner `l` into its edge's radial cycle.
    fn radial_insert(&mut self, l: LoopId) {
        let Some(e) = self.loops.get(l).map(|l| l.edge) else { return };
        let Some(first) = self.edges.get(e).and_then(|e| e.radial) else {
            if let Some(edge) = self.edges.get_mut(e) {
                edge.radial = Some(l);
            }
            return;
        };
        let Some(next) = self.loops.get(first).map(|f| f.radial_next) else { return };
        if let Some(corner) = self.loops.get_mut(l) {
            corner.radial_prev = first;
            corner.radial_next = next;
        }
        if let Some(corner) = self.loops.get_mut(first) {
            corner.radial_next = l;
        }
        if let Some(corner) = self.loops.get_mut(next) {
            corner.radial_prev = l;
        }
    }

    /// Takes corner `l` out of its edge's radial cycle.
    fn radial_remove(&mut self, l: LoopId) {
        let Some((e, prev, next)) = self.loops.get(l).map(|c| (c.edge, c.radial_prev, c.radial_next)) else { return };
        if next == l {
            if let Some(edge) = self.edges.get_mut(e) {
                edge.radial = None;
            }
            return;
        }
        if let Some(corner) = self.loops.get_mut(prev) {
            corner.radial_next = next;
        }
        if let Some(corner) = self.loops.get_mut(next) {
            corner.radial_prev = prev;
        }
        if let Some(edge) = self.edges.get_mut(e)
            && edge.radial == Some(l)
        {
            edge.radial = Some(next);
        }
    }
}

/// The normal of the polygon through `points`, by Newell's method, its length twice the polygon's area.
fn newell(points: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        n += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n
}

/// Cuts the polygon through `points`, which faces along `normal`, into triangles of indices into `points`, by ear
/// clipping in the polygon's plane. A polygon that crosses itself, where no ear is left, is finished as a fan.
fn triangulate(points: &[Vec3], normal: Vec3) -> Vec<[u32; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    // Two axes in the polygon's plane, so that counter-clockwise about `normal` is counter-clockwise in 2D.
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let flat: Vec<(f32, f32)> = points.iter().map(|p| (p.dot(u), p.dot(v))).collect();
    let cross = |a: usize, b: usize, c: usize| {
        let (ax, ay) = flat[a];
        let (bx, by) = flat[b];
        let (cx, cy) = flat[c];
        (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
    };
    let inside = |p: usize, a: usize, b: usize, c: usize| cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0;
    let mut left: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while left.len() > 3 {
        let m = left.len();
        let ear = (0..m).find(|&i| {
            let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
            cross(a, b, c) > 0.0
                && !left
                    .iter()
                    .any(|&p| p != a && p != b && p != c && flat[p] != flat[a] && flat[p] != flat[b] && flat[p] != flat[c] && inside(p, a, b, c))
        });
        let Some(i) = ear else { break };
        let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
        out.push([a as u32, b as u32, c as u32]);
        left.remove(i);
    }
    // What is left: the last triangle, or a fan over a polygon that crosses itself.
    for i in 1..left.len().saturating_sub(1) {
        out.push([left[0] as u32, left[i] as u32, left[i + 1] as u32]);
    }
    out
}
