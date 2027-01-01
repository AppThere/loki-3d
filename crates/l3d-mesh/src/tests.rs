use std::collections::HashMap;

use super::*;

#[test]
fn each_level_of_detail_splits_every_triangle_in_four() {
    let coarse = TriMesh::icosphere(1.0, 2).unwrap();
    let fine = TriMesh::icosphere(1.0, 3).unwrap();
    assert_eq!(fine.triangle_count(), coarse.triangle_count() * 4);
}

#[test]
fn a_sphere_is_closed_and_round() {
    let sphere = TriMesh::icosphere(2.0, 3).unwrap();
    // Closed: every edge is shared by exactly two triangles, one each way round, so there are no cracks to see through.
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    for t in sphere.indices.chunks(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    assert!(edges.values().all(|&n| n == 0), "an edge is open or used twice the same way round");
    for (p, n) in sphere.positions.iter().zip(&sphere.normals) {
        assert!((p.length() - 2.0).abs() < 1e-4, "a point off the sphere: {p}");
        assert!(p.normalize().dot(*n) > 0.999, "a normal that doesn't point out: {n} at {p}");
    }
    // Faces wind counter-clockwise seen from outside, so a renderer that culls back faces keeps them.
    for t in sphere.indices.chunks(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| sphere.positions[i as usize]);
        assert!((b - a).cross(c - a).dot(a + b + c) > 0.0, "a face turned inwards");
    }
}

#[test]
fn details_and_radii_out_of_range_are_refused() {
    assert!(TriMesh::icosphere(1.0, MAX_ICOSPHERE_DETAIL + 1).is_err());
    assert!(TriMesh::icosphere(0.0, 1).is_err());
    assert!(TriMesh::icosphere(f32::NAN, 1).is_err());
}
