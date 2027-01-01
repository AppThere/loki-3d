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
