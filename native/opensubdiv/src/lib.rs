//! Subdivision surfaces through Pixar's OpenSubdiv: a cage of polygons refined with Catmull-Clark, the smooth surface
//! most modelling tools draw for a subdivided mesh.
//!
//! [`refine`] is the whole interface. It checks the cage before OpenSubdiv sees it, so a bad index or count is an
//! error, never a crash, and it refuses work that would run out of memory. OpenSubdiv's source is vendored unmodified
//! in `vendor/`, under its own licence (`vendor/LICENSE.txt` and `vendor/NOTICE.txt`, which must ship with the app).

use std::ffi::c_float;

/// The most times [`refine`] splits a cage. Each level makes four faces of every quad.
pub const MAX_LEVEL: u32 = 6;

/// The most faces [`refine`] makes. A level that would make more is refused rather than left to run out of memory.
pub const MAX_FACES: usize = 4_000_000;

/// An edge of the cage held sharper than the smooth surface would make it: 0 is smooth, 10 and up is a hard edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crease {
    pub a: u32,
    pub b: u32,
    pub sharpness: f32,
}

/// The polygons to subdivide: points, then each face as its size and its vertices in order around it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cage<'a> {
    pub positions: &'a [[f32; 3]],
    pub face_sizes: &'a [u32],
    pub face_indices: &'a [u32],
    pub creases: &'a [Crease],
}

/// A refined mesh. After one level or more every face is a quad, so `face_sizes` is all 4s.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refined {
    pub positions: Vec<[f32; 3]>,
    pub face_sizes: Vec<u32>,
    pub face_indices: Vec<u32>,
}

/// Opaque: the C binding's refined mesh.
#[repr(C)]
struct OsdMesh {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn l3d_osd_version() -> i32;
    fn l3d_osd_refine(
        positions: *const c_float,
        vertex_count: i32,
        face_sizes: *const i32,
        face_count: i32,
        face_indices: *const i32,
        crease_pairs: *const i32,
        crease_weights: *const c_float,
        crease_count: i32,
        level: i32,
        out: *mut *mut OsdMesh,
    ) -> i32;
    fn l3d_osd_mesh_vertex_count(m: *const OsdMesh) -> i32;
    fn l3d_osd_mesh_positions(m: *const OsdMesh) -> *const c_float;
    fn l3d_osd_mesh_face_count(m: *const OsdMesh) -> i32;
    fn l3d_osd_mesh_face_sizes(m: *const OsdMesh) -> *const i32;
    fn l3d_osd_mesh_index_count(m: *const OsdMesh) -> i32;
    fn l3d_osd_mesh_face_indices(m: *const OsdMesh) -> *const i32;
    fn l3d_osd_mesh_free(m: *mut OsdMesh);
}

/// OpenSubdiv's version, as major, minor and patch.
pub fn version() -> (u32, u32, u32) {
    // SAFETY: takes nothing and returns a constant.
    let n = u32::try_from(unsafe { l3d_osd_version() }).unwrap_or(0);
    (n / 10_000, n / 100 % 100, n % 100)
}

fn count(n: usize, what: &str) -> Result<i32, String> {
    i32::try_from(n).map_err(|_| format!("the cage has too many {what}: {n}"))
}

/// Refines `cage` `level` times with Catmull-Clark. Boundary edges stay where they are and boundary corners stay sharp.
/// Level 0 gives the cage back as OpenSubdiv reads it.
pub fn refine(cage: &Cage<'_>, level: u32) -> Result<Refined, String> {
    if level > MAX_LEVEL {
        return Err(format!("subdivision goes up to level {MAX_LEVEL}, not {level}"));
    }
    let vertices = cage.positions.len();
    if cage.face_sizes.is_empty() {
        return Err("the cage has no faces to subdivide".to_owned());
    }
    if let Some(p) = cage.positions.iter().flatten().find(|v| !v.is_finite()) {
        return Err(format!("a point of the cage is not a number: {p}"));
    }
    let mut at = 0usize;
    let mut first_level_faces = 0usize;
    for (f, &size) in cage.face_sizes.iter().enumerate() {
        let size = size as usize;
        if size < 3 {
            return Err(format!("face {f} has {size} corners; a face needs at least 3"));
        }
        let Some(face) = cage.face_indices.get(at..at + size) else {
            return Err(format!("face {f} runs past the end of the index list"));
        };
        for (i, &v) in face.iter().enumerate() {
            if v as usize >= vertices {
                return Err(format!("face {f} uses point {v}, but the cage has {vertices}"));
            }
            if face[..i].contains(&v) {
                return Err(format!("face {f} uses point {v} twice"));
            }
        }
        at += size;
        first_level_faces += size;
    }
    if at != cage.face_indices.len() {
        return Err(format!("the faces use {at} indices, but the list has {}", cage.face_indices.len()));
    }
    for (i, c) in cage.creases.iter().enumerate() {
        if c.a as usize >= vertices || c.b as usize >= vertices || c.a == c.b {
            return Err(format!("crease {i} is not an edge between two points of the cage"));
        }
        if !(c.sharpness.is_finite() && c.sharpness >= 0.0) {
            return Err(format!("crease {i}'s sharpness must be 0 or more, not {}", c.sharpness));
        }
    }
    let faces = if level == 0 { cage.face_sizes.len() } else { first_level_faces.saturating_mul(4usize.saturating_pow(level - 1)) };
    if faces > MAX_FACES {
        return Err(format!("level {level} would make {faces} faces, more than the {MAX_FACES} allowed"));
    }

    let positions: Vec<f32> = cage.positions.iter().flatten().copied().collect();
    let sizes: Vec<i32> = cage.face_sizes.iter().map(|&s| count(s as usize, "corners in a face")).collect::<Result<_, _>>()?;
    let indices: Vec<i32> = cage.face_indices.iter().map(|&v| count(v as usize, "points")).collect::<Result<_, _>>()?;
    let pairs: Vec<i32> = cage.creases.iter().flat_map(|c| [c.a, c.b]).map(|v| count(v as usize, "points")).collect::<Result<_, _>>()?;
    let weights: Vec<f32> = cage.creases.iter().map(|c| c.sharpness).collect();
    let mut out: *mut OsdMesh = std::ptr::null_mut();
    // SAFETY: every pointer is to a live Vec of the length its count says (checked above: each index is below the
    // point count, the faces use exactly the index list, each crease names two points), and `out` is a valid place
    // for the result. The binding catches every C++ exception.
    let code = unsafe {
        l3d_osd_refine(
            positions.as_ptr(),
            count(vertices, "points")?,
            sizes.as_ptr(),
            count(sizes.len(), "faces")?,
            indices.as_ptr(),
            pairs.as_ptr(),
            weights.as_ptr(),
            count(weights.len(), "creases")?,
            count(level as usize, "levels")?,
            &mut out,
        )
    };
    match code {
        0 if !out.is_null() => {}
        -1 => return Err("OpenSubdiv refused the cage's topology".to_owned()),
        -2 => return Err("subdivision ran out of memory".to_owned()),
        _ => return Err("subdivision failed".to_owned()),
    }
    let mesh = MeshGuard(out);
    mesh.read()
}

/// Frees the binding's mesh however reading it ends.
struct MeshGuard(*mut OsdMesh);

impl Drop for MeshGuard {
    fn drop(&mut self) {
        // SAFETY: a mesh from l3d_osd_refine, freed once, here.
        unsafe { l3d_osd_mesh_free(self.0) }
    }
}

impl MeshGuard {
    /// Copies the mesh out, checking what the binding answered rather than trusting it.
    fn read(&self) -> Result<Refined, String> {
        let m = self.0.cast_const();
        // SAFETY: `m` is a live mesh; each accessor reads its own vector, and the slices are copied out before the
        // guard frees it.
        let (vertex_count, face_count, index_count) =
            unsafe { (l3d_osd_mesh_vertex_count(m), l3d_osd_mesh_face_count(m), l3d_osd_mesh_index_count(m)) };
        let bad = || "subdivision answered an impossible mesh".to_owned();
        let vertex_count = usize::try_from(vertex_count).map_err(|_| bad())?;
        let face_count = usize::try_from(face_count).map_err(|_| bad())?;
        let index_count = usize::try_from(index_count).map_err(|_| bad())?;
        let slice = |p: *const i32, n: usize| -> &[i32] {
            if n == 0 || p.is_null() {
                &[]
            } else {
                // SAFETY: `p` points at the mesh's vector of `n` elements, alive for the guard's lifetime.
                unsafe { std::slice::from_raw_parts(p, n) }
            }
        };
        // SAFETY: the accessors return the start of the mesh's vectors.
        let (points, sizes, indices) = unsafe { (l3d_osd_mesh_positions(m), l3d_osd_mesh_face_sizes(m), l3d_osd_mesh_face_indices(m)) };
        let points: &[f32] = if vertex_count == 0 || points.is_null() {
            &[]
        } else {
            // SAFETY: three floats per point, in the mesh's vector, alive for the guard's lifetime.
            unsafe { std::slice::from_raw_parts(points, vertex_count * 3) }
        };
        let sizes = slice(sizes, face_count);
        let indices = slice(indices, index_count);
        let face_sizes: Vec<u32> = sizes.iter().map(|&s| u32::try_from(s).map_err(|_| bad())).collect::<Result<_, _>>()?;
        if face_sizes.iter().map(|&s| s as usize).sum::<usize>() != indices.len() {
            return Err(bad());
        }
        let face_indices: Vec<u32> =
            indices.iter().map(|&v| u32::try_from(v).ok().filter(|&v| (v as usize) < vertex_count).ok_or_else(bad)).collect::<Result<_, _>>()?;
        let positions = points.as_chunks::<3>().0.to_vec();
        Ok(Refined { positions, face_sizes, face_indices })
    }
}
