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

/// A cube of side 2 around the origin, its six faces counter-clockwise seen from outside.
fn cube() -> EditMesh {
    let points: Vec<Vec3> = (0..8)
        .map(|i| Vec3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 }))
        .collect();
    let faces = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]];
    EditMesh::from_polygons(&points, &faces).unwrap()
}

/// Checks that `mesh` is closed: every edge shared by exactly two triangles, once each way round.
fn assert_closed(mesh: &TriMesh) {
    let key = |p: Vec3| p.to_array().map(f32::to_bits);
    let mut edges: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in mesh.indices.chunks(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| key(mesh.positions[i as usize]));
        for (a, b) in [(a, b), (b, c), (c, a)] {
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    assert!(edges.values().all(|&n| n == 0), "the triangles leave a crack or overlap");
}

#[test]
fn a_cube_is_one_closed_surface() {
    let cube = cube();
    cube.validate().unwrap();
    // Euler's formula for a surface with no holes: V − E + F = 2.
    let (v, e, f) = (cube.vert_count() as i64, cube.edge_count() as i64, cube.face_count() as i64);
    assert_eq!(v - e + f, 2);
    for e in cube.edges() {
        assert_eq!(cube.edge_faces(e).len(), 2, "an edge of a closed surface has a face each side");
    }
    for v in cube.verts() {
        assert_eq!(cube.vert_edges(v).len(), 3);
        assert_eq!(cube.vert_faces(v).len(), 3);
    }
    for f in cube.faces() {
        let out = cube.face_center(f).unwrap();
        assert!(cube.face_normal(f).unwrap().dot(out) > 0.0, "a face that points in");
    }
}

#[test]
fn faces_become_outward_triangles_with_no_cracks() {
    let cube = cube();
    let (tris, from) = cube.to_tri_mesh();
    assert_eq!(from.len(), tris.triangle_count());
    assert!(tris.triangle_count() > cube.face_count(), "each square is cut into triangles");
    assert_closed(&tris);
    for t in tris.indices.chunks(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| tris.positions[i as usize]);
        assert!((b - a).cross(c - a).dot(a + b + c) > 0.0, "a triangle turned inwards");
    }
}

#[test]
fn a_concave_face_keeps_its_area_as_triangles() {
    // An L: a 2 × 2 square with a 1 × 1 corner cut out, so area 3, and one corner reaching inwards. It starts next to
    // that corner, so a plain fan from the first corner would spill outside.
    let points = [(2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0), (0.0, 0.0), (2.0, 0.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
    let mesh = EditMesh::from_polygons(&points, &[vec![0, 1, 2, 3, 4, 5]]).unwrap();
    let (tris, _) = mesh.to_tri_mesh();
    let mut area = 0.0;
    for t in tris.indices.chunks(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| tris.positions[i as usize]);
        let twice = (b - a).cross(c - a);
        assert!(twice.z > 0.0, "a triangle outside the L or turned over");
        area += twice.length() / 2.0;
    }
    assert!((area - 3.0).abs() < 1e-4, "the triangles cover {area}, not the L's 3");
}

#[test]
fn deleting_keeps_the_links_whole() {
    let mut cube = cube();
    let top = cube.faces().find(|&f| cube.face_normal(f).unwrap().z > 0.5).unwrap();
    let rim = cube.face_edges(top);
    cube.remove_face(top).unwrap();
    cube.validate().unwrap();
    // The hole's rim is now a border: one face each.
    assert!(rim.iter().all(|&e| cube.edge_faces(e).len() == 1));
    assert!(cube.edges().filter(|e| !rim.contains(e)).all(|e| cube.edge_faces(e).len() == 2));

    let corner = cube.verts().next().unwrap();
    let before = (cube.edge_count(), cube.face_count());
    let gone = (cube.vert_edges(corner).len(), cube.vert_faces(corner).len());
    cube.remove_vert(corner).unwrap();
    cube.validate().unwrap();
    assert_eq!((cube.edge_count(), cube.face_count()), (before.0 - gone.0, before.1 - gone.1));
    // A stale id is refused or answers nothing, and never reaches another element.
    assert!(cube.position(corner).is_none());
    assert!(cube.remove_vert(corner).is_err());
    assert!(cube.vert_edges(corner).is_empty());
}

#[test]
fn an_edge_can_join_more_than_two_faces() {
    // Three fins on one edge, as a modeler makes mid-way through a tool: the structure holds them, unlike a half-edge
    // mesh, which can't.
    let points = [(0.0, 0.0, 0.0), (0.0, 0.0, 1.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0)].map(|(x, y, z)| Vec3::new(x, y, z));
    let mesh = EditMesh::from_polygons(&points, &[vec![0, 1, 2], vec![0, 1, 3], vec![0, 1, 4]]).unwrap();
    mesh.validate().unwrap();
    let spine = mesh.edges().find(|&e| mesh.edge_faces(e).len() > 1).unwrap();
    assert_eq!(mesh.edge_faces(spine).len(), 3);
}

#[test]
fn faces_that_cannot_be_are_refused() {
    let mut mesh = EditMesh::new();
    let [a, b, c] = [Vec3::X, Vec3::Y, Vec3::Z].map(|p| mesh.add_vert(p).unwrap());
    assert!(mesh.add_face(&[a, b]).is_err());
    assert!(mesh.add_face(&[a, b, a]).is_err());
    mesh.add_face(&[a, b, c]).unwrap();
    assert!(mesh.add_face(&[b, c, a]).is_err(), "the same triangle twice");
    assert!(mesh.add_vert(Vec3::NAN).is_err());
    assert!(mesh.set_position(a, Vec3::INFINITY).is_err());
    assert!(EditMesh::from_polygons(&[Vec3::ZERO], &[vec![0, 1, 2]]).is_err());
    mesh.validate().unwrap();
}

#[test]
fn a_triangle_mesh_comes_in_as_one_closed_surface() {
    let sphere = TriMesh::icosphere(1.0, 2).unwrap();
    let (mesh, skipped) = EditMesh::from_tri_mesh(&sphere).unwrap();
    assert_eq!(skipped, 0);
    mesh.validate().unwrap();
    assert_eq!(mesh.face_count(), sphere.triangle_count());
    assert!(mesh.edges().all(|e| mesh.edge_faces(e).len() == 2), "the shared vertices became separate ones");
    assert_eq!(mesh.vert_count() as i64 - mesh.edge_count() as i64 + mesh.face_count() as i64, 2);
    // A broken triangle is left out, not a reason to refuse the rest.
    let mut broken = sphere.clone();
    broken.indices.extend([0, 0, 1]);
    let (mesh, skipped) = EditMesh::from_tri_mesh(&broken).unwrap();
    assert_eq!((skipped, mesh.face_count()), (1, sphere.triangle_count()));
}
