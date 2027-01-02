use std::collections::HashMap;

use glam::Vec2;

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

/// The volume a closed mesh holds, positive when its faces point out (the divergence theorem over its triangles).
fn volume(mesh: &EditMesh) -> f32 {
    let (tris, _) = mesh.to_tri_mesh();
    tris.indices.chunks(3).map(|t| tris.positions[t[0] as usize].dot(tris.positions[t[1] as usize].cross(tris.positions[t[2] as usize])) / 6.0).sum()
}

/// Checks that every edge has two faces that pass along it in opposite directions, so the faces agree on which side
/// is out.
fn assert_closed_and_consistent(mesh: &EditMesh) {
    let mut directed = std::collections::HashSet::new();
    for f in mesh.faces() {
        let corners = mesh.face_verts(f);
        for (i, &a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            assert!(directed.insert((a, b)), "two faces pass along an edge the same way");
        }
    }
    assert!(directed.iter().all(|&(a, b)| directed.contains(&(b, a))), "an edge with a face on one side only");
}

#[test]
fn closed_shapes_are_whole_and_face_out() {
    use shapes::*;
    let pi = std::f32::consts::PI;
    // Each shape with the volume of the smooth shape it stands for: a faceted one holds a little less.
    let cases = [
        ("cube", cube(2.0).unwrap(), 8.0, 2),
        ("UV sphere", uv_sphere(1.0, 32, 16).unwrap(), 4.0 / 3.0 * pi, 2),
        ("ico sphere", ico_sphere(1.0, 3).unwrap(), 4.0 / 3.0 * pi, 2),
        ("cylinder", cylinder(1.0, 2.0, 32).unwrap(), 2.0 * pi, 2),
        ("cone", cone(1.0, 2.0, 32).unwrap(), 2.0 * pi / 3.0, 2),
        ("torus", torus(1.0, 0.25, 48, 12).unwrap(), 2.0 * pi * pi * 0.25 * 0.25, 0),
    ];
    for (name, mesh, smooth, euler) in cases {
        mesh.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_closed_and_consistent(&mesh);
        let chi = mesh.vert_count() as i64 - mesh.edge_count() as i64 + mesh.face_count() as i64;
        assert_eq!(chi, euler, "{name} has a hole or a seam");
        let v = volume(&mesh);
        assert!(v > 0.9 * smooth && v <= smooth * 1.0001, "{name} holds {v}, against {smooth} for the smooth shape");
    }
}

#[test]
fn round_shapes_are_quads_away_from_their_poles() {
    let sphere = shapes::uv_sphere(1.0, 12, 6).unwrap();
    let tris = sphere.faces().filter(|&f| sphere.face_len(f) == Some(3)).count();
    assert_eq!(tris, 2 * 12, "only the fans at the poles are triangles");
    assert!(sphere.faces().all(|f| matches!(sphere.face_len(f), Some(3 | 4))));
    let cylinder = shapes::cylinder(1.0, 1.0, 10).unwrap();
    assert_eq!(cylinder.faces().filter(|&f| cylinder.face_len(f) == Some(10)).count(), 2, "a face at each end");
}

#[test]
fn flat_shapes_face_up_with_a_border() {
    for (name, mesh) in
        [("plane", shapes::plane(2.0).unwrap()), ("grid", shapes::grid(2.0, 4, 3).unwrap()), ("circle", shapes::circle(1.0, 16).unwrap())]
    {
        mesh.validate().unwrap();
        assert!(mesh.faces().all(|f| mesh.face_normal(f).unwrap().y > 0.99), "{name} has a face that doesn't face up");
        assert!(mesh.edges().any(|e| mesh.edge_faces(e).len() == 1), "{name} has no border");
    }
    let grid = shapes::grid(2.0, 4, 3).unwrap();
    assert_eq!(grid.face_count(), 12);
    // Inside edges are shared; only the rim is a border.
    let border = grid.edges().filter(|&e| grid.edge_faces(e).len() == 1).count();
    assert_eq!(border, 2 * (4 + 3));
}

#[test]
fn shapes_out_of_range_are_refused() {
    use shapes::*;
    assert!(cube(0.0).is_err());
    assert!(cube(f32::NAN).is_err());
    assert!(circle(1.0, 2).is_err());
    assert!(uv_sphere(1.0, MAX_SEGMENTS + 1, 8).is_err());
    assert!(uv_sphere(1.0, 8, 1).is_err());
    assert!(ico_sphere(1.0, MAX_ICO_DETAIL + 1).is_err());
    assert!(grid(1.0, 0, 1).is_err());
    assert!(torus(1.0, 1.0, 8, 8).is_err(), "a tube as wide as the ring closes the hole");
    assert!(cone(1.0, -1.0, 8).is_err());
}

#[test]
fn polygons_come_back_as_they_went() {
    let torus = shapes::torus(1.0, 0.3, 8, 6).unwrap();
    let (points, faces) = torus.to_polygons();
    let again = EditMesh::from_polygons(&points, &faces).unwrap();
    assert_eq!((again.vert_count(), again.edge_count(), again.face_count()), (torus.vert_count(), torus.edge_count(), torus.face_count()));
    assert!((volume(&again) - volume(&torus)).abs() < 1e-5);
}

#[test]
fn a_mesh_split_at_its_corners_is_joined_when_opened_for_editing() {
    // Drawn flat, a cube's corners are split three ways, one copy for each face's normal.
    let (split, _) = cube().to_tri_mesh();
    let (apart, _) = EditMesh::from_tri_mesh(&split).unwrap();
    let (joined, skipped) = EditMesh::from_tri_mesh_welded(&split).unwrap();
    assert_eq!(skipped, 0);
    assert!(joined.vert_count() < apart.vert_count());
    assert_eq!(joined.vert_count() as i64 - joined.edge_count() as i64 + joined.face_count() as i64, 2);
    assert_closed_and_consistent(&joined);
    joined.validate().unwrap();
}

#[test]
fn a_selection_covers_the_elements_it_encloses() {
    let mesh = cube();
    let face = mesh.faces().next().unwrap();
    let by_face = mesh.cover(&[Element::Face(face)]);
    assert_eq!((by_face.vertices.len(), by_face.edges.len(), by_face.faces.len()), (4, 4, 1));
    // The same corners chosen as vertices cover the same face, and nothing else.
    let corners: Vec<Element> = mesh.face_verts(face).into_iter().map(Element::Vertex).collect();
    assert_eq!(mesh.cover(&corners), by_face);
    // Three of its edges, though they touch every corner, don't close the face.
    let three: Vec<Element> = mesh.face_edges(face).into_iter().take(3).map(Element::Edge).collect();
    let by_edges = mesh.cover(&three);
    assert_eq!((by_edges.vertices.len(), by_edges.edges.len(), by_edges.faces.len()), (4, 3, 0));
    assert_eq!(mesh.cover(&[]), Covered::default());
}

#[test]
fn an_element_number_names_it_until_it_is_deleted() {
    let mut mesh = cube();
    let face = mesh.faces().next().unwrap();
    let number = Element::Face(face).number();
    assert_eq!(mesh.element(ElementKind::Face, number), Some(Element::Face(face)));
    assert_eq!(mesh.element(ElementKind::Face, number + 12345), None);
    mesh.remove_face(face).unwrap();
    assert_eq!(mesh.element(ElementKind::Face, number), None);
}

#[test]
fn seams_and_texture_places_survive_plain_polygons_and_a_new_face_has_no_place() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let faces: Vec<FaceId> = mesh.faces().collect();
    let edge = mesh.face_edges(faces[0])[0];
    mesh.set_seam(edge, true).unwrap();
    let square = [Vec2::new(0.0, 0.0), Vec2::new(0.5, 0.0), Vec2::new(0.5, 0.5), Vec2::new(0.0, 0.5)];
    mesh.set_face_uvs(faces[0], &square).unwrap();
    assert!(mesh.set_face_uvs(faces[1], &square[..3]).is_err(), "a square face needs four places");
    assert!(mesh.set_face_uvs(faces[1], &[Vec2::NAN; 4]).is_err(), "a place must be numbers");
    assert_eq!((mesh.seam_count(), mesh.uv_face_count()), (1, 1));

    let data = mesh.to_polygon_data();
    let again = EditMesh::from_polygon_data(&data).unwrap();
    again.validate().unwrap();
    assert_eq!(again.to_polygon_data(), data, "the same polygons, seams and places come back");
    assert_eq!((again.seam_count(), again.uv_face_count()), (1, 1));
    let placed = again.faces().find(|f| again.face_uvs(*f).is_some()).unwrap();
    assert_eq!(again.face_uvs(placed).unwrap(), square);

    let mut grown = again.clone();
    let v: Vec<VertId> = grown.face_verts(placed);
    let extra = grown.add_vert(Vec3::splat(5.0)).unwrap();
    let f = grown.add_face(&[v[0], extra, v[1]]).unwrap();
    assert!(grown.face_uvs(f).is_none(), "a new face waits for the next unwrap");
    assert!(!grown.is_seam(grown.edge_between(v[0], extra).unwrap()), "and a new edge is no seam");

    let mut bad = data.clone();
    bad.seams.push([0, 7]);
    assert!(EditMesh::from_polygon_data(&bad).is_err(), "opposite corners of the cube share no edge");
}
