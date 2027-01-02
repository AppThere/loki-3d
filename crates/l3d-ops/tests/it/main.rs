//! The edit tools, on meshes built from the starting shapes.

use glam::{Mat4, Vec3};
use l3d_mesh::{EditMesh, Element, FaceId, shapes};
use l3d_ops::{extrude_faces, inset_faces};

/// The face whose centre lies furthest along `way`.
fn face_towards(mesh: &EditMesh, way: Vec3) -> Option<FaceId> {
    let mut faces: Vec<FaceId> = mesh.faces().collect();
    faces.sort_by(|a, b| {
        let (a, b) = (mesh.face_center(*a).unwrap_or_default().dot(way), mesh.face_center(*b).unwrap_or_default().dot(way));
        a.total_cmp(&b)
    });
    faces.last().copied()
}

/// How many faces use each edge, as counts of edges by that number.
fn edge_uses(mesh: &EditMesh) -> Vec<usize> {
    mesh.edges().map(|e| mesh.edge_faces(e).len()).collect()
}

fn pull(mesh: &mut EditMesh, faces: &[FaceId], by: Vec3) -> Result<usize, String> {
    let selected: Vec<Element> = faces.iter().map(|f| Element::Face(*f)).collect();
    mesh.transform_selected(&selected, Mat4::from_translation(by))
}

#[test]
fn an_extruded_cube_face_stays_closed_and_every_face_faces_out() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let top = face_towards(&mesh, Vec3::Y).unwrap();
    let (verts, faces) = (mesh.vert_count(), mesh.face_count());
    let out = extrude_faces(&mut mesh, &[top]).unwrap();
    assert!(out.normal.dot(Vec3::Y) > 0.99, "the top faces up");
    assert_eq!((out.faces.len(), out.sides.len()), (1, 4));
    assert!(mesh.face_count() > faces && mesh.vert_count() > verts);
    assert!(mesh.face_len(top).is_none(), "the old face is gone");
    pull(&mut mesh, &out.faces, out.normal).unwrap();
    mesh.validate().unwrap();
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "every edge still joins two faces, so the solid is closed");
    let middle = mesh.verts().filter_map(|v| mesh.position(v)).sum::<Vec3>() / mesh.vert_count() as f32;
    for f in mesh.faces().collect::<Vec<_>>() {
        let (c, n) = (mesh.face_center(f).unwrap(), mesh.face_normal(f).unwrap());
        assert!(n.dot(c - middle) > 0.0, "a face points in");
    }
    assert!(mesh.face_center(out.faces[0]).unwrap().y > 1.5, "the new top moved out");
}

#[test]
fn an_extruded_plane_grows_walls_and_stays_open_underneath() {
    let mut mesh = shapes::plane(2.0).unwrap();
    let face = face_towards(&mesh, Vec3::Y).unwrap();
    let out = extrude_faces(&mut mesh, &[face]).unwrap();
    pull(&mut mesh, &out.faces, Vec3::Y).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.sides.len(), 4, "each of the plane's open edges gets a wall");
    assert_eq!(edge_uses(&mesh).iter().filter(|n| **n == 1).count(), 4, "the bottom rim stays open");
}

#[test]
fn faces_side_by_side_move_out_as_one_piece() {
    let mut mesh = shapes::grid(2.0, 2, 1).unwrap();
    let both: Vec<FaceId> = mesh.faces().collect();
    let out = extrude_faces(&mut mesh, &both).unwrap();
    assert_eq!(out.sides.len(), 6, "no wall between the two faces, only around them");
    let [a, b] = [out.faces[0], out.faces[1]];
    let shared = mesh.face_edges(a).into_iter().filter(|e| mesh.face_edges(b).contains(e)).count();
    assert_eq!(shared, 1, "the two new faces still share their edge");
    pull(&mut mesh, &out.faces, Vec3::Y).unwrap();
    mesh.validate().unwrap();
}

#[test]
fn nothing_a_closed_whole_or_a_missing_face_is_refused_and_leaves_the_mesh_alone() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let before = mesh.to_polygons();
    assert!(extrude_faces(&mut mesh, &[]).is_err());
    let all: Vec<FaceId> = mesh.faces().collect();
    assert!(extrude_faces(&mut mesh, &all).is_err(), "a whole cube points every way");
    let gone = face_towards(&mesh, Vec3::X).unwrap();
    let mut other = shapes::cube(2.0).unwrap();
    other.remove_face(gone).unwrap();
    assert!(extrude_faces(&mut other, &[gone]).is_err());
    assert_eq!(mesh.to_polygons(), before);
}

/// Face `f`'s area.
fn area(mesh: &EditMesh, f: FaceId) -> f32 {
    mesh.face_triangles(f).iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).length() / 2.0).sum()
}

#[test]
fn an_inset_cube_face_gets_a_rim_of_the_width_asked_for_and_the_solid_stays_closed() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let top = face_towards(&mesh, Vec3::Y).unwrap();
    let out = inset_faces(&mut mesh, &[top], 0.25).unwrap();
    assert_eq!((out.faces.len(), out.rim.len()), (1, 4));
    mesh.validate().unwrap();
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "still closed");
    let inner = out.faces[0];
    assert!(area(&mesh, inner) < 4.0 && area(&mesh, inner) > 0.0, "the new face is smaller than the old");
    for v in mesh.face_verts(inner) {
        let p = mesh.position(v).unwrap();
        assert!((p.y - 1.0).abs() < 1e-5, "it stays on the face");
        assert!((p.x.abs() - 0.75).abs() < 1e-5 && (p.z.abs() - 0.75).abs() < 1e-5, "a quarter in from each edge: {p}");
    }
    for f in out.rim.iter().chain(&out.faces) {
        assert!(mesh.face_normal(*f).unwrap().dot(Vec3::Y) > 0.99, "the rim and the new face face up like the old face");
    }
}

#[test]
fn an_inset_region_insets_only_its_outline_even_round_an_inside_corner() {
    // An L of three squares: the grid's corner square is left out, so the L has one corner that turns inwards.
    let mut mesh = shapes::grid(2.0, 2, 2).unwrap();
    let corner = face_towards(&mesh, Vec3::new(1.0, 0.0, 1.0)).unwrap();
    let ell: Vec<FaceId> = mesh.faces().filter(|f| *f != corner).collect();
    let before: f32 = ell.iter().map(|f| area(&mesh, *f)).sum();
    let out = inset_faces(&mut mesh, &ell, 0.1).unwrap();
    assert_eq!(out.rim.len(), 8, "one rim face for each edge of the L's outline");
    mesh.validate().unwrap();
    let after: f32 = out.faces.iter().map(|f| area(&mesh, *f)).sum();
    assert!(after < before && after > before / 2.0);
    for f in out.faces.iter().chain(&out.rim) {
        assert!(mesh.face_normal(*f).unwrap().dot(Vec3::Y) > 0.99, "no face folds over, the inside corner included");
    }
    let shared = |a: FaceId, b: FaceId| mesh.face_edges(a).into_iter().any(|e| mesh.face_edges(b).contains(&e));
    assert!(out.faces.iter().all(|a| out.faces.iter().any(|b| a != b && shared(*a, *b))), "the smaller faces stay joined");
}

#[test]
fn an_inset_needs_a_border_faces_and_a_thickness_above_nothing() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let before = mesh.to_polygons();
    let top = face_towards(&mesh, Vec3::Y).unwrap();
    for t in [0.0, -1.0, f32::NAN] {
        assert!(inset_faces(&mut mesh, &[top], t).is_err());
    }
    assert!(inset_faces(&mut mesh, &[], 0.1).is_err());
    let all: Vec<FaceId> = mesh.faces().collect();
    assert!(inset_faces(&mut mesh, &all, 0.1).is_err(), "a whole cube has no edge to inset from");
    assert_eq!(mesh.to_polygons(), before);
}
