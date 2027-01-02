//! Meshes: a compact triangle mesh for drawing and files, and the editable mesh that edit tools work on.
//!
//! [`TriMesh`] is the compact form: shared vertices with normals, and three indices per triangle. The viewport draws
//! it, and phase 0 of the plan uses [`TriMesh::icosphere`] to measure the viewport with a mesh of up to 1.3 million
//! triangles.
//!
//! [`EditMesh`] is the editable mesh: a radial-edge structure that knows which faces share an edge and which edges
//! meet at a vertex, so edit tools can walk it. It is designed from published papers, such as Weiler's on the
//! radial-edge structure, never from another program's source.

use std::collections::HashMap;

use glam::Vec3;

mod edit;
mod select;
pub mod shapes;
pub use edit::{EdgeId, EditMesh, FaceId, PolygonData, VertId};
pub use select::{Covered, Element, ElementKind};

/// The finest icosphere [`TriMesh::icosphere`] builds: 20 × 4⁸ = 1,310,720 triangles, past the plan's 1M test.
pub const MAX_ICOSPHERE_DETAIL: u32 = 8;

/// A triangle mesh with one normal per vertex: what the viewport uploads and draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Three vertex indices per triangle, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
}

impl TriMesh {
    /// How many triangles the mesh has.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// The smallest box around every vertex, as its lowest and highest corners; `None` for a mesh with no vertices.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = *self.positions.first()?;
        Some(self.positions.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
    }

    /// A sphere made by splitting each face of an icosahedron into four, `detail` times, and pushing the new points
    /// out to the sphere. It has 20 × 4^`detail` triangles, all nearly the same size, and no seams: every edge is shared
    /// by exactly two triangles. `detail` above [`MAX_ICOSPHERE_DETAIL`] is refused, with the reason.
    pub fn icosphere(radius: f32, detail: u32) -> Result<Self, String> {
        if detail > MAX_ICOSPHERE_DETAIL {
            return Err(format!("a sphere's detail goes up to {MAX_ICOSPHERE_DETAIL}, not {detail}"));
        }
        if !(radius.is_finite() && radius > 0.0) {
            return Err(format!("a sphere's radius must be a positive number, not {radius}"));
        }
        let (mut points, mut faces) = icosahedron();
        for _ in 0..detail {
            let mut midpoints: HashMap<(u32, u32), u32> = HashMap::with_capacity(faces.len() * 3 / 2);
            let mut next = Vec::with_capacity(faces.len() * 4);
            for [a, b, c] in faces {
                let ab = midpoint(&mut points, &mut midpoints, a, b);
                let bc = midpoint(&mut points, &mut midpoints, b, c);
                let ca = midpoint(&mut points, &mut midpoints, c, a);
                next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
            }
            faces = next;
        }
        Ok(Self { positions: points.iter().map(|p| *p * radius).collect(), normals: points, indices: faces.into_iter().flatten().collect() })
    }
}

/// The twelve corners of an icosahedron on the unit sphere, and its twenty faces.
fn icosahedron() -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let points = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalize())
    .collect();
    let faces = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    (points, faces)
}

/// The point halfway along edge `a`–`b`, on the unit sphere, made once and shared by both faces of the edge.
fn midpoint(points: &mut Vec<Vec3>, made: &mut HashMap<(u32, u32), u32>, a: u32, b: u32) -> u32 {
    let key = (a.min(b), a.max(b));
    *made.entry(key).or_insert_with(|| {
        let p = (points[a as usize] + points[b as usize]).normalize();
        points.push(p);
        // Fewer than 2³² points: the finest sphere allowed has about 655 thousand.
        u32::try_from(points.len() - 1).unwrap_or(u32::MAX)
    })
}

#[cfg(test)]
mod tests;
