//! The shapes a model starts from: plane, grid, cube, circle, UV sphere, ico sphere, cylinder, cone and torus.
//!
//! Each is an [`EditMesh`] of quads where it can be, centred on the origin with Y up, its faces counter-clockwise
//! seen from outside. Sizes and counts out of range are refused with the range, so a slip of the pen can't ask for
//! a shape of a billion faces.

use std::f32::consts::{PI, TAU};

use glam::Vec3;

use crate::{EditMesh, TriMesh};

/// The most segments around a round shape.
pub const MAX_SEGMENTS: u32 = 512;
/// The most rings from pole to pole, or around a torus's tube.
pub const MAX_RINGS: u32 = 256;
/// The most cuts each way across a grid.
pub const MAX_CUTS: u32 = 500;
/// The finest ico sphere: 20 × 4⁵ = 20,480 triangles, still light enough to edit.
pub const MAX_ICO_DETAIL: u32 = 5;

fn positive(what: &str, v: f32) -> Result<f32, String> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(format!("a {what} must be a positive number, not {v}")) }
}

fn count(what: &str, v: u32, lo: u32, hi: u32) -> Result<u32, String> {
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("{what} go from {lo} to {hi}, not {v}")) }
}

/// `n` points around the Y axis at height `y`, starting on +X and turning towards +Z.
fn ring(radius: f32, y: f32, n: u32) -> impl Iterator<Item = Vec3> {
    (0..n).map(move |k| {
        let a = TAU * k as f32 / n as f32;
        Vec3::new(radius * a.cos(), y, radius * a.sin())
    })
}

/// The side of a band between two rings of `n` points: `lower` starts at index `lo`, `upper` at `up`.
fn band(faces: &mut Vec<Vec<u32>>, lo: u32, up: u32, n: u32) {
    for k in 0..n {
        let j = (k + 1) % n;
        faces.push(vec![lo + k, up + k, up + j, lo + j]);
    }
}

/// A square of side `size` lying flat, facing up.
pub fn plane(size: f32) -> Result<EditMesh, String> {
    grid(size, 1, 1)
}

/// A flat square of side `size`, facing up, cut into `x_cuts` by `z_cuts` squares.
pub fn grid(size: f32, x_cuts: u32, z_cuts: u32) -> Result<EditMesh, String> {
    let size = positive("grid's size", size)?;
    let (nx, nz) = (count("a grid's cuts", x_cuts, 1, MAX_CUTS)?, count("a grid's cuts", z_cuts, 1, MAX_CUTS)?);
    let h = size / 2.0;
    let mut points = Vec::with_capacity(((nx + 1) * (nz + 1)) as usize);
    for i in 0..=nx {
        for j in 0..=nz {
            points.push(Vec3::new(-h + size * i as f32 / nx as f32, 0.0, -h + size * j as f32 / nz as f32));
        }
    }
    let at = |i: u32, j: u32| i * (nz + 1) + j;
    let mut faces = Vec::with_capacity((nx * nz) as usize);
    for i in 0..nx {
        for j in 0..nz {
            faces.push(vec![at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    EditMesh::from_polygons(&points, &faces)
}

/// A cube of side `size`.
pub fn cube(size: f32) -> Result<EditMesh, String> {
    let h = positive("cube's size", size)? / 2.0;
    let points: Vec<Vec3> =
        (0..8).map(|i| Vec3::new(if i & 1 == 0 { -h } else { h }, if i & 2 == 0 { -h } else { h }, if i & 4 == 0 { -h } else { h })).collect();
    let faces = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]];
    EditMesh::from_polygons(&points, &faces)
}

/// A flat disc of `segments` sides, facing up: one face, which is how a modeler usually starts one.
pub fn circle(radius: f32, segments: u32) -> Result<EditMesh, String> {
    let r = positive("circle's radius", radius)?;
    let n = count("A circle's segments", segments, 3, MAX_SEGMENTS)?;
    let points: Vec<Vec3> = ring(r, 0.0, n).collect();
    EditMesh::from_polygons(&points, &[(0..n).rev().collect()])
}

/// A sphere of `segments` around and `rings` from pole to pole: quads, and triangles at the poles.
pub fn uv_sphere(radius: f32, segments: u32, rings: u32) -> Result<EditMesh, String> {
    let r = positive("sphere's radius", radius)?;
    let n = count("A sphere's segments", segments, 3, MAX_SEGMENTS)?;
    let m = count("A sphere's rings", rings, 2, MAX_RINGS)?;
    let mut points = vec![Vec3::new(0.0, r, 0.0), Vec3::new(0.0, -r, 0.0)];
    for j in 1..m {
        let a = PI * j as f32 / m as f32;
        points.extend(ring(r * a.sin(), r * a.cos(), n));
    }
    // Ring j (1 at the top) starts at this index.
    let start = |j: u32| 2 + (j - 1) * n;
    let mut faces = Vec::new();
    for k in 0..n {
        faces.push(vec![start(1) + k, 0, start(1) + (k + 1) % n]);
    }
    for j in 1..m - 1 {
        band(&mut faces, start(j + 1), start(j), n);
    }
    for k in 0..n {
        faces.push(vec![start(m - 1) + (k + 1) % n, 1, start(m - 1) + k]);
    }
    EditMesh::from_polygons(&points, &faces)
}

/// A sphere of even triangles, [`TriMesh::icosphere`] with its corners shared.
pub fn ico_sphere(radius: f32, detail: u32) -> Result<EditMesh, String> {
    let detail = count("An ico sphere's details", detail, 0, MAX_ICO_DETAIL)?;
    let (mesh, _) = EditMesh::from_tri_mesh(&TriMesh::icosphere(positive("sphere's radius", radius)?, detail)?)?;
    Ok(mesh)
}

/// A cylinder of `segments` sides, `depth` tall, with a face at each end.
pub fn cylinder(radius: f32, depth: f32, segments: u32) -> Result<EditMesh, String> {
    let r = positive("cylinder's radius", radius)?;
    let h = positive("cylinder's depth", depth)? / 2.0;
    let n = count("A cylinder's segments", segments, 3, MAX_SEGMENTS)?;
    let points: Vec<Vec3> = ring(r, -h, n).chain(ring(r, h, n)).collect();
    let mut faces = vec![(0..n).collect(), (n..2 * n).rev().collect()];
    band(&mut faces, 0, n, n);
    EditMesh::from_polygons(&points, &faces)
}

/// A cone of `segments` sides, `depth` tall, with a face at its base.
pub fn cone(radius: f32, depth: f32, segments: u32) -> Result<EditMesh, String> {
    let r = positive("cone's radius", radius)?;
    let h = positive("cone's depth", depth)? / 2.0;
    let n = count("A cone's segments", segments, 3, MAX_SEGMENTS)?;
    let mut points: Vec<Vec3> = ring(r, -h, n).collect();
    points.push(Vec3::new(0.0, h, 0.0));
    let mut faces = vec![(0..n).collect()];
    faces.extend((0..n).map(|k| vec![k, n, (k + 1) % n]));
    EditMesh::from_polygons(&points, &faces)
}

/// A ring doughnut lying flat: `major` from the middle to the tube's centre, `minor` the tube's radius, `segments`
/// around the ring and `rings` around the tube.
pub fn torus(major: f32, minor: f32, segments: u32, rings: u32) -> Result<EditMesh, String> {
    let big = positive("torus's ring radius", major)?;
    let small = positive("torus's tube radius", minor)?;
    if small >= big {
        return Err(format!("a torus's tube radius must be less than its ring radius, not {small} against {big}"));
    }
    let n = count("A torus's segments", segments, 3, MAX_SEGMENTS)?;
    let m = count("A torus's rings", rings, 3, MAX_RINGS)?;
    let mut points = Vec::with_capacity((n * m) as usize);
    for k in 0..n {
        let a = TAU * k as f32 / n as f32;
        for l in 0..m {
            let b = TAU * l as f32 / m as f32;
            let out = big + small * b.cos();
            points.push(Vec3::new(out * a.cos(), small * b.sin(), out * a.sin()));
        }
    }
    let at = |k: u32, l: u32| (k % n) * m + l % m;
    let mut faces = Vec::with_capacity((n * m) as usize);
    for k in 0..n {
        for l in 0..m {
            faces.push(vec![at(k, l), at(k, l + 1), at(k + 1, l + 1), at(k + 1, l)]);
        }
    }
    EditMesh::from_polygons(&points, &faces)
}
