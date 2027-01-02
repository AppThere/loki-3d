use glam::Vec3;

use super::*;

#[test]
fn a_smooth_cube_grows_finer_with_each_level_and_stays_inside_its_cage() {
    let mut triangles = 0;
    for level in 0..=3 {
        let mesh = smooth_cube(2.0, level).unwrap();
        assert!(mesh.triangle_count() > triangles, "level {level} added no triangles");
        triangles = mesh.triangle_count();
        let (lo, hi) = mesh.bounds().unwrap();
        assert!(lo.cmpge(Vec3::splat(-1.0)).all() && hi.cmple(Vec3::splat(1.0)).all());
    }
}

#[test]
fn every_normal_of_a_smooth_cube_points_out() {
    let mesh = smooth_cube(2.0, 2).unwrap();
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    assert!(mesh.positions.iter().zip(&mesh.normals).all(|(p, n)| p.dot(*n) > 0.0));
}

#[test]
fn a_bad_cage_or_level_is_refused() {
    assert!(smooth_cube(2.0, MAX_SUBDIVISION_LEVEL + 1).is_err());
    assert!(smooth_cube(0.0, 1).is_err());
    let mut cage = PolyMesh::cube(1.0);
    cage.face_indices[3] = 99;
    assert!(subdivide(&cage, 1).is_err());
    assert!(cage.to_tri_mesh().is_err());
}

/// Half a box: the cube's faces on the +X side of the origin, open where it was cut.
fn half_box() -> l3d_mesh::EditMesh {
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let points = vec![
        p(0.0, -1.0, -1.0),
        p(1.0, -1.0, -1.0),
        p(1.0, 1.0, -1.0),
        p(0.0, 1.0, -1.0),
        p(0.0, -1.0, 1.0),
        p(1.0, -1.0, 1.0),
        p(1.0, 1.0, 1.0),
        p(0.0, 1.0, 1.0),
    ];
    // Bottom, top, back, front and the +X side; the side at X = 0 is left open for the mirror to close.
    let faces = vec![vec![0, 1, 5, 4], vec![3, 7, 6, 2], vec![0, 3, 2, 1], vec![4, 5, 6, 7], vec![1, 2, 6, 5]];
    l3d_mesh::EditMesh::from_polygons(&points, &faces).unwrap()
}

fn closed(mesh: &l3d_mesh::EditMesh) -> bool {
    mesh.edges().all(|e| mesh.edge_faces(e).len() == 2)
}

#[test]
fn mirroring_half_a_box_across_x_closes_it_into_a_whole_box_that_faces_out() {
    let half = half_box();
    let whole = evaluate(&half, &[Modifier::new("mirror").unwrap()]).unwrap();
    whole.validate().unwrap();
    assert_eq!((whole.vert_count(), whole.face_count()), (12, 10), "the cut's corners are shared, the rest doubled");
    assert!(closed(&whole), "the halves join along the cut");
    assert!(whole.faces().all(|f| whole.face_normal(f).unwrap().dot(whole.face_center(f).unwrap()) > 0.0), "every face faces out");
    assert_eq!((half.vert_count(), half.face_count()), (8, 5), "the stack leaves the mesh it ran over alone");
}

#[test]
fn without_merging_the_halves_stay_apart_and_more_axes_make_more_pieces() {
    let mut m = Modifier::new("mirror").unwrap();
    m.set(&serde_json::json!({"merge": false})).unwrap();
    let apart = evaluate(&half_box(), std::slice::from_ref(&m)).unwrap();
    assert_eq!(apart.vert_count(), 16);
    assert!(!closed(&apart), "the cut stays open on both halves");

    m.set(&serde_json::json!({"axes": [true, true, true]})).unwrap();
    let eight = evaluate(&half_box(), &[m.clone()]).unwrap();
    assert_eq!(eight.face_count(), 5 * 8, "a copy for every corner of space");
    m.set(&serde_json::json!({"enabled": false})).unwrap();
    assert_eq!(evaluate(&half_box(), &[m]).unwrap().face_count(), 5, "a modifier that's off changes nothing");
}

#[test]
fn a_modifier_reads_back_as_it_was_written_and_refuses_bad_settings_whole() {
    let mut m = Modifier::new("mirror").unwrap();
    m.set(&serde_json::json!({"name": "Left and right", "axes": [false, true, true], "distance": 0.25})).unwrap();
    assert_eq!(Modifier::from_json(&m.to_json()).unwrap(), m);
    let before = m.clone();
    assert!(m.set(&serde_json::json!({"merge": false, "axes": [true, 1, false]})).is_err(), "an axis that isn't true or false");
    assert!(m.set(&serde_json::json!({"distance": -1})).is_err());
    assert!(m.set(&serde_json::json!({"count": 3})).is_err(), "a setting mirror doesn't have");
    assert!(m.set(&serde_json::json!({"type": "array"})).is_err());
    assert_eq!(m, before, "a refused change leaves every setting as it was");
    assert!(Modifier::new("teapot").is_err());
    assert!(Modifier::from_json(&serde_json::json!({"name": "no type"})).is_err());
}
