//! The non-destructive modifier stack: mirror, array, subdivision surface (OpenSubdiv), solidify, bevel, boolean,
//! displace, weld, decimate and armature.
//!
//! The stack is a list of [`Modifier`]s that [`evaluate`] runs in turn over a mesh's own polygons, leaving the
//! polygons as they are: what the views draw and the exports write is the result. Mirror, array, subdivision,
//! solidify and boolean are written so far; the others come later in phase 2 of the plan. [`subdivide`] smooths a polygon cage with
//! Catmull-Clark through Pixar's OpenSubdiv, which the subdivision modifier runs, and [`smooth_cube`] makes the cage
//! everyone starts from.

pub use boolean::{MAX_BOOLEAN_TRIANGLES, Operation, boolean_solids};
use glam::Vec3;
use l3d_mesh::TriMesh;
pub use l3d_opensubdiv::{Crease, MAX_LEVEL as MAX_SUBDIVISION_LEVEL};
pub use stack::{
    Array, Boolean, MAX_ARRAY_COUNT, MAX_MODIFIERS, Mirror, Modifier, ModifierKind, Operands, Solidify, Subdivision, array, evaluate, evaluate_with,
    mirror, operands, solidify, subdivision,
};

mod boolean;
mod stack;

/// A polygon mesh as a modeller edits it: points, and faces of three or more corners listed counter-clockwise seen from
/// outside, one after another, each as many indices long as its entry in `face_sizes`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PolyMesh {
    pub positions: Vec<Vec3>,
    pub face_sizes: Vec<u32>,
    pub face_indices: Vec<u32>,
    pub creases: Vec<Crease>,
}

impl PolyMesh {
    /// A cube `size` wide, centred on the origin: six square faces.
    pub fn cube(size: f32) -> Self {
        let h = size / 2.0;
        let positions =
            [[-h, -h, -h], [h, -h, -h], [h, h, -h], [-h, h, -h], [-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]].map(Vec3::from_array).to_vec();
        let face_indices = vec![0, 3, 2, 1, 4, 5, 6, 7, 0, 1, 5, 4, 1, 2, 6, 5, 2, 3, 7, 6, 3, 0, 4, 7];
        Self { positions, face_sizes: vec![4; 6], face_indices, creases: Vec::new() }
    }

    /// The mesh for drawing: each face split into a fan of triangles, with one normal per vertex averaged from the
    /// faces around it, weighted by their area.
    pub fn to_tri_mesh(&self) -> Result<TriMesh, String> {
        let mut indices = Vec::with_capacity(self.face_indices.len() * 3);
        let mut normals = vec![Vec3::ZERO; self.positions.len()];
        let point = |i: u32| self.positions.get(i as usize).copied().ok_or_else(|| format!("a face uses point {i}, past the last"));
        let mut at = 0usize;
        for &size in &self.face_sizes {
            let face = self.face_indices.get(at..at + size as usize).ok_or("a face runs past the end of the index list")?;
            at += size as usize;
            let [first, rest @ ..] = face else { continue };
            for pair in rest.windows(2) {
                let (a, b, c) = (*first, pair[0], pair[1]);
                let normal = (point(b)? - point(a)?).cross(point(c)? - point(a)?);
                for v in [a, b, c] {
                    normals[v as usize] += normal;
                }
                indices.extend([a, b, c]);
            }
        }
        let normals = normals.into_iter().map(|n| n.try_normalize().unwrap_or(Vec3::Z)).collect();
        Ok(TriMesh { positions: self.positions.clone(), normals, indices })
    }
}

/// Smooths `cage` with Catmull-Clark subdivision, `level` times: each level splits every face into quads and pulls
/// the points toward a smooth surface. Level 0 is the cage itself. Levels above [`MAX_SUBDIVISION_LEVEL`], and cages
/// with a bad index or a point that is not a number, are refused with the reason.
pub fn subdivide(cage: &PolyMesh, level: u32) -> Result<PolyMesh, String> {
    let points: Vec<[f32; 3]> = cage.positions.iter().map(|p| p.to_array()).collect();
    let refined = l3d_opensubdiv::refine(
        &l3d_opensubdiv::Cage { positions: &points, face_sizes: &cage.face_sizes, face_indices: &cage.face_indices, creases: &cage.creases },
        level,
    )?;
    Ok(PolyMesh {
        positions: refined.positions.into_iter().map(Vec3::from_array).collect(),
        face_sizes: refined.face_sizes,
        face_indices: refined.face_indices,
        creases: Vec::new(),
    })
}

/// A cube `size` wide, subdivided `level` times: the rounded box a subdivision modeller starts from.
pub fn smooth_cube(size: f32, level: u32) -> Result<TriMesh, String> {
    if !(size.is_finite() && size > 0.0) {
        return Err(format!("a cube's size must be a positive number, not {size}"));
    }
    subdivide(&PolyMesh::cube(size), level)?.to_tri_mesh()
}

#[cfg(test)]
mod tests;
