//! The edit tools, on meshes built from the starting shapes.

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::{EdgeId, EditMesh, Element, FaceId, shapes};
use l3d_ops::{MAX_LOOP_CUTS, bevel_edges, bridge_edges, extrude_faces, groups_by_distance, inset_faces, knife, loop_cut, merge_verts, unwrap};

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

/// An edge whose ends differ most along `way`, as a sloped or upright edge would.
fn edge_along(mesh: &EditMesh, way: Vec3) -> Option<EdgeId> {
    let reach = |e: EdgeId| mesh.edge_verts(e).and_then(|[a, b]| Some((mesh.position(a)? - mesh.position(b)?).dot(way).abs())).unwrap_or(0.0);
    let mut edges: Vec<EdgeId> = mesh.edges().collect();
    edges.sort_by(|a, b| reach(*a).total_cmp(&reach(*b)));
    edges.last().copied()
}

#[test]
fn a_loop_cut_round_a_cube_closes_and_splits_each_side_into_even_strips() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let upright = edge_along(&mesh, Vec3::Y).unwrap();
    let faces = mesh.face_count();
    let out = loop_cut(&mut mesh, upright, 2).unwrap();
    mesh.validate().unwrap();
    assert!(out.closed, "the ring runs round the four sides and back");
    assert_eq!((out.verts.len(), out.edges.len()), (8, 8), "two new vertices on each upright edge, joined round");
    assert_eq!(mesh.face_count(), faces + 8, "each side became three strips");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the solid stays closed");
    let mut heights: Vec<f32> = out.verts.iter().filter_map(|v| mesh.position(*v)).map(|p| p.y).collect();
    heights.sort_by(f32::total_cmp);
    assert!(heights[0] > -1.0 && heights[7] < 1.0, "the cuts lie between the top and the bottom");
    assert!((heights[3] - heights[0]) < 1e-4 && (heights[7] - heights[4]) < 1e-4, "each cut is level");
    let (low, high) = (heights[0] + 1.0, heights[4] - heights[0]);
    assert!((low - high).abs() < 1e-4 && (1.0 - heights[7] - high).abs() < 1e-4, "the strips are even");
    for e in &out.edges {
        let [a, b] = mesh.edge_verts(*e).unwrap();
        assert!((mesh.position(a).unwrap().y - mesh.position(b).unwrap().y).abs() < 1e-4, "a ring edge runs level");
    }
}

#[test]
fn a_loop_cut_stops_at_a_cap_and_the_cap_keeps_the_new_vertices() {
    let mut mesh = shapes::cylinder(1.0, 2.0, 8).unwrap();
    let top = face_towards(&mesh, Vec3::Y).unwrap();
    let corners = mesh.face_len(top).unwrap();
    let rim = mesh.face_edges(top)[0];
    let out = loop_cut(&mut mesh, rim, 3).unwrap();
    mesh.validate().unwrap();
    assert!(!out.closed, "the ring runs down one side and stops at the caps");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the caps stay joined, so the solid stays closed");
    let caps: Vec<usize> = [Vec3::Y, -Vec3::Y].iter().filter_map(|w| face_towards(&mesh, *w)).filter_map(|f| mesh.face_len(f)).collect();
    assert_eq!(caps, vec![corners + 3, corners + 3], "each cap gained the cuts on its edge");
}

#[test]
fn a_loop_cut_on_a_grid_runs_border_to_border() {
    let mut mesh = shapes::grid(2.0, 4, 4).unwrap();
    let edge = edge_along(&mesh, Vec3::Z).unwrap();
    let (faces, open) = (mesh.face_count(), edge_uses(&mesh).iter().filter(|n| **n == 1).count());
    let out = loop_cut(&mut mesh, edge, 1).unwrap();
    mesh.validate().unwrap();
    assert!(!out.closed);
    assert!(mesh.face_count() > faces, "the ring's faces were split");
    assert_eq!(edge_uses(&mesh).iter().filter(|n| **n == 1).count(), open + 2, "the ring's two border edges were split in two");
}

#[test]
fn a_loop_cut_needs_four_sided_faces_and_a_sensible_count() {
    let cone = shapes::cone(1.0, 2.0, 8).unwrap();
    let side = edge_along(&cone, Vec3::Y).unwrap();
    let mut copy = cone.clone();
    assert!(loop_cut(&mut copy, side, 1).is_err(), "a cone's sides are three-sided");
    let cube = shapes::cube(2.0).unwrap();
    let edge = cube.edges().next().unwrap();
    for cuts in [0, MAX_LOOP_CUTS + 1] {
        let mut copy = cube.clone();
        assert!(loop_cut(&mut copy, edge, cuts).is_err(), "{cuts} cuts are refused");
        assert_eq!(copy.face_count(), cube.face_count(), "a refusal changes nothing");
    }
}

/// Whether every face of a closed solid points away from its middle.
fn faces_point_out(mesh: &EditMesh) -> bool {
    let middle = mesh.verts().filter_map(|v| mesh.position(v)).sum::<Vec3>() / mesh.vert_count() as f32;
    mesh.faces().all(|f| match (mesh.face_center(f), mesh.face_normal(f)) {
        (Some(c), Some(n)) => n.dot(c - middle) > 0.0,
        _ => false,
    })
}

#[test]
fn a_bevelled_cube_edge_becomes_a_slanted_face_and_the_solid_stays_closed() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let edge = edge_along(&mesh, Vec3::X).unwrap();
    let beside: Vec<Vec3> = mesh.edge_faces(edge).iter().filter_map(|f| mesh.face_normal(*f)).collect();
    let (verts, faces) = (mesh.vert_count(), mesh.face_count());
    let out = bevel_edges(&mut mesh, &[edge], 0.25).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.faces.len(), 1);
    assert!(out.corners.is_empty(), "a lone edge on a cube leaves no gap at its ends");
    assert_eq!((mesh.vert_count(), mesh.face_count()), (verts + 2, faces + 1), "each end became two vertices");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the solid stays closed");
    assert!(faces_point_out(&mesh));
    let n = mesh.face_normal(out.faces[0]).unwrap();
    assert!(beside.iter().all(|b| n.dot(*b) > 0.5), "the new face leans between the two it replaced the edge of");
}

#[test]
fn a_cube_bevelled_on_every_edge_gets_a_corner_face_at_each_corner() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let edges: Vec<_> = mesh.edges().collect();
    let out = bevel_edges(&mut mesh, &edges, 0.2).unwrap();
    mesh.validate().unwrap();
    assert_eq!((out.faces.len(), out.corners.len()), (12, 8));
    assert!(out.corners.iter().all(|f| mesh.face_len(*f) == Some(3)), "three bevels meet at each corner");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2));
    assert!(faces_point_out(&mesh));
    let reach = mesh.verts().filter_map(|v| mesh.position(v)).map(|p| p.abs().max_element()).fold(0.0f32, f32::max);
    assert!(reach <= 1.0 + 1e-4, "nothing pokes out of the old cube");
}

#[test]
fn a_bevel_inside_a_grid_keeps_the_vertices_other_edges_still_need() {
    let mut mesh = shapes::grid(2.0, 4, 4).unwrap();
    let inner = |mesh: &EditMesh, e| mesh.edge_verts(e).is_some_and(|ends| ends.iter().all(|v| mesh.vert_edges(*v).len() == 4));
    let edge = mesh.edges().find(|e| inner(&mesh, *e)).unwrap();
    let open = edge_uses(&mesh).iter().filter(|n| **n == 1).count();
    let out = bevel_edges(&mut mesh, &[edge], 0.1).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.faces.len(), 1);
    assert!(out.corners.is_empty());
    assert_eq!(mesh.face_len(out.faces[0]), Some(6), "each end keeps its vertex for the edge straight on, in the bevel face");
    assert_eq!(edge_uses(&mesh).iter().filter(|n| **n == 1).count(), open, "the grid's border is untouched");
    assert!(mesh.faces().all(|f| mesh.face_normal(f).is_some_and(|n| n.y > 0.99)), "the grid stays flat and facing up");
}

#[test]
fn a_bevel_needs_edges_between_two_faces_and_a_width_that_fits() {
    let cube = shapes::cube(2.0).unwrap();
    let edge = cube.edges().next().unwrap();
    for width in [0.0, -1.0, f32::NAN, 2.0] {
        let mut copy = cube.clone();
        assert!(bevel_edges(&mut copy, &[edge], width).is_err(), "a width of {width} is refused");
    }
    let all: Vec<_> = cube.edges().collect();
    let mut copy = cube.clone();
    assert!(bevel_edges(&mut copy, &all, 1.0).is_err(), "bevels from both ends of an edge would meet");
    let mut plane = shapes::plane(2.0).unwrap();
    let border = plane.edges().next().unwrap();
    assert!(bevel_edges(&mut plane, &[border], 0.1).is_err(), "a border edge has one face");
    assert!(bevel_edges(&mut plane, &[], 0.1).is_err());
}

#[test]
fn a_knife_through_a_whole_cube_cuts_a_ring_and_the_solid_stays_closed() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let faces: Vec<FaceId> = mesh.faces().collect();
    let out = knife(&mut mesh, &faces, Vec3::new(0.3, 0.0, 0.0), Vec3::X, &|_| true).unwrap();
    mesh.validate().unwrap();
    assert_eq!((out.edges.len(), out.verts.len()), (4, 4), "the four faces the plane crosses are split");
    assert_eq!(mesh.face_count(), 10);
    assert!(out.verts.iter().all(|v| mesh.position(*v).is_some_and(|p| (p.x - 0.3).abs() < 1e-5)), "the new vertices lie on the plane");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the solid stays closed");
    assert!(faces_point_out(&mesh));
}

#[test]
fn a_knife_on_one_face_leaves_its_neighbours_joined_to_the_new_vertices() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let front = face_towards(&mesh, Vec3::Z).unwrap();
    let out = knife(&mut mesh, &[front], Vec3::ZERO, Vec3::X, &|_| true).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.edges.len(), 1);
    assert_eq!(mesh.face_count(), 7, "only the front face is split");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the faces above and below gained the cut's ends, so nothing is open");
    assert_eq!(mesh.faces().filter(|f| mesh.face_len(*f) == Some(5)).count(), 2, "the top and bottom faces each gained a corner");
    let [a, b] = mesh.edge_verts(out.edges[0]).unwrap().map(|v| mesh.position(v).unwrap());
    assert!((a - b).normalize().dot(Vec3::Y).abs() > 0.99, "the cut runs straight up the front");
}

#[test]
fn a_knife_cuts_only_where_the_line_reaches() {
    let mut mesh = shapes::grid(2.0, 4, 4).unwrap();
    let faces: Vec<FaceId> = mesh.faces().collect();
    let before = mesh.face_count();
    let out = knife(&mut mesh, &faces, Vec3::new(0.1, 0.0, 0.0), Vec3::X, &|p| p.z < 0.25).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.edges.len(), 2, "two of the four squares in the plane's row lie where the line reaches");
    assert_eq!(mesh.face_count(), before + 2);
    assert!(out.verts.iter().all(|v| mesh.position(*v).is_some_and(|p| p.z < 0.25)));
    assert!(mesh.faces().all(|f| mesh.face_normal(f).is_some_and(|n| n.y > 0.99)), "the grid stays flat and facing up");
}

#[test]
fn a_knife_needs_a_line_that_crosses_a_face() {
    let cube = shapes::cube(2.0).unwrap();
    let faces: Vec<FaceId> = cube.faces().collect();
    let mut copy = cube.clone();
    assert!(knife(&mut copy, &faces, Vec3::ZERO, Vec3::ZERO, &|_| true).is_err(), "a line with no length");
    assert!(knife(&mut copy, &[], Vec3::ZERO, Vec3::X, &|_| true).is_err(), "no faces");
    assert!(knife(&mut copy, &faces, Vec3::new(5.0, 0.0, 0.0), Vec3::X, &|_| true).is_err(), "a plane beside the cube");
    assert!(knife(&mut copy, &faces, Vec3::ZERO, Vec3::X, &|_| false).is_err(), "a line that reaches nothing");
    assert_eq!((copy.face_count(), copy.vert_count()), (cube.face_count(), cube.vert_count()), "a refusal changes nothing");
}

/// Whether the two faces on every edge go along it opposite ways, so the surface has one outside throughout.
fn one_outside(mesh: &EditMesh) -> bool {
    mesh.edges().all(|e| {
        let Some([a, b]) = mesh.edge_verts(e) else { return false };
        let along = |f: &FaceId| {
            let corners = mesh.face_verts(*f);
            corners.iter().zip(corners.iter().cycle().skip(1)).any(|(p, q)| (*p, *q) == (a, b))
        };
        let faces = mesh.edge_faces(e);
        faces.len() != 2 || along(&faces[0]) != along(&faces[1])
    })
}

/// The outline edges of `faces`.
fn outline(mesh: &EditMesh, faces: &[FaceId]) -> Vec<EdgeId> {
    faces.iter().flat_map(|f| mesh.face_edges(*f)).collect()
}

#[test]
fn bridging_the_holes_of_two_opposite_cube_faces_makes_a_tunnel() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let mut ends = Vec::new();
    for way in [Vec3::Z, -Vec3::Z] {
        let face = face_towards(&mesh, way).unwrap();
        ends.extend(inset_faces(&mut mesh, &[face], 0.4).unwrap().faces);
    }
    let edges = outline(&mesh, &ends);
    for f in ends {
        mesh.remove_face(f).unwrap();
    }
    let out = bridge_edges(&mut mesh, &edges).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.faces.len(), 4);
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the tunnel closes the two holes");
    assert!(one_outside(&mesh));
    for f in &out.faces {
        let n = mesh.face_normal(*f).unwrap();
        assert!(n.z.abs() < 1e-4, "each tunnel wall runs straight through, untwisted");
        assert!(mesh.face_center(*f).unwrap().dot(n) < 0.0, "and faces into the hole, where the tunnel's outside is");
    }
}

#[test]
fn bridging_two_squares_turned_against_each_other_makes_a_box_without_a_twist() {
    // A square facing down and, above it, a larger one facing up whose corners are listed from a different start.
    let points = [
        Vec3::new(-1.0, 0.0, -1.0),
        Vec3::new(1.0, 0.0, -1.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(-1.0, 0.0, 1.0),
        Vec3::new(1.5, 2.0, 1.5),
        Vec3::new(1.5, 2.0, -1.5),
        Vec3::new(-1.5, 2.0, -1.5),
        Vec3::new(-1.5, 2.0, 1.5),
    ];
    let mut mesh = EditMesh::from_polygons(&points, &[vec![0, 1, 2, 3], vec![4, 5, 6, 7]]).unwrap();
    assert!(mesh.faces().all(|f| mesh.face_normal(f).unwrap().y.abs() > 0.99));
    let edges: Vec<EdgeId> = mesh.edges().collect();
    let out = bridge_edges(&mut mesh, &edges).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.faces.len(), 4);
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the box is closed");
    assert!(one_outside(&mesh));
    assert!(faces_point_out(&mesh), "every side leans out, with no crossed corners");
}

#[test]
fn bridging_two_open_runs_joins_them_end_to_end() {
    // Two strips of two squares each, side by side with a gap between their facing borders.
    let mut points = Vec::new();
    for x in [0.0, 1.0, 3.0, 4.0] {
        for z in [0.0, 1.0, 2.0] {
            points.push(Vec3::new(x, 0.0, z));
        }
    }
    let at = |i: u32, j: u32| i * 3 + j;
    let faces = vec![
        vec![at(0, 0), at(0, 1), at(1, 1), at(1, 0)],
        vec![at(0, 1), at(0, 2), at(1, 2), at(1, 1)],
        vec![at(2, 0), at(2, 1), at(3, 1), at(3, 0)],
        vec![at(2, 1), at(2, 2), at(3, 2), at(3, 1)],
    ];
    let mut mesh = EditMesh::from_polygons(&points, &faces).unwrap();
    let facing: Vec<EdgeId> = mesh
        .edges()
        .filter(|e| mesh.edge_verts(*e).is_some_and(|ends| ends.iter().all(|v| mesh.position(*v).is_some_and(|p| p.x == 1.0 || p.x == 3.0))))
        .collect();
    assert_eq!(facing.len(), 4);
    let open = edge_uses(&mesh).iter().filter(|n| **n == 1).count();
    let out = bridge_edges(&mut mesh, &facing).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.faces.len(), 2);
    assert_eq!(edge_uses(&mesh).iter().filter(|n| **n == 1).count(), open - 4 + 2, "the facing borders close, two gap ends stay open");
    assert!(mesh.faces().all(|f| mesh.face_normal(f).is_some_and(|n| n.y > 0.99)), "the new faces face up like the strips");
}

#[test]
fn a_bridge_needs_two_matching_runs_of_open_edges() {
    let cube = shapes::cube(2.0).unwrap();
    let mut copy = cube.clone();
    let edge = cube.edges().next().unwrap();
    assert!(bridge_edges(&mut copy, &[edge]).is_err(), "a cube's edges already have two faces");
    let mut plane = shapes::plane(2.0).unwrap();
    let border: Vec<EdgeId> = plane.edges().collect();
    assert!(bridge_edges(&mut plane, &border).is_err(), "one loop alone");
    assert!(bridge_edges(&mut plane, &[]).is_err());
    let points =
        [Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 1.0), Vec3::new(0.0, 1.0, 1.0)];
    let mut shapes_apart = EditMesh::from_polygons(&points, &[vec![0, 1, 2], vec![3, 4, 5, 6]]).unwrap();
    let all: Vec<EdgeId> = shapes_apart.edges().collect();
    assert!(bridge_edges(&mut shapes_apart, &all).is_err(), "three corners can't pair with four");
    assert_eq!((copy.face_count(), plane.face_count(), shapes_apart.face_count()), (6, 1, 2), "a refusal changes nothing");
}

/// The vertices of `mesh` whose place lies more than half way along `way`.
fn verts_towards(mesh: &EditMesh, way: Vec3) -> Vec<l3d_mesh::VertId> {
    let mut verts: Vec<_> = mesh.verts().filter(|v| mesh.position(*v).is_some_and(|p| p.dot(way) > 0.5)).collect();
    verts.sort();
    verts
}

#[test]
fn merging_the_top_corners_of_a_cube_at_their_centre_makes_a_closed_pyramid() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let top = verts_towards(&mesh, Vec3::Y);
    let centre = top.iter().filter_map(|v| mesh.position(*v)).sum::<Vec3>() / top.len() as f32;
    let out = merge_verts(&mut mesh, std::slice::from_ref(&top), &[centre]).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.removed, top.len() - 1);
    assert_eq!(mesh.position(out.verts[0]), Some(centre), "the kept vertex moved to the centre");
    assert_eq!((mesh.vert_count(), mesh.face_count()), (5, 5), "four triangles on the bottom square, the top face gone");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2), "the pyramid is closed");
    assert!(one_outside(&mesh) && faces_point_out(&mesh), "the sides still face out");
}

#[test]
fn merging_the_ends_of_an_edge_turns_its_two_faces_into_triangles() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let e = edge_along(&mesh, Vec3::X).unwrap();
    let [a, b] = mesh.edge_verts(e).unwrap();
    let middle = (mesh.position(a).unwrap() + mesh.position(b).unwrap()) / 2.0;
    let (edges, faces) = (mesh.edge_count(), mesh.face_count());
    merge_verts(&mut mesh, &[vec![a, b]], &[middle]).unwrap();
    mesh.validate().unwrap();
    assert_eq!(mesh.edge_count(), edges - 1, "the edge shrank away");
    assert_eq!(mesh.face_count(), faces, "no face went");
    assert_eq!(mesh.faces().filter(|f| mesh.face_len(*f) == Some(3)).count(), 2, "the faces on the edge are now triangles");
    assert!(edge_uses(&mesh).iter().all(|n| *n == 2) && one_outside(&mesh));
}

#[test]
fn merging_by_distance_welds_a_seam_and_coincident_faces_into_one_surface() {
    // Two squares side by side, each on its own vertices, and a third laid over the second the other way up.
    let at = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let positions = vec![
        at(0.0, 0.0),
        at(0.0, 1.0),
        at(1.0, 1.0),
        at(1.0, 0.0),
        at(1.0, 0.0),
        at(1.0, 1.0),
        at(2.0, 1.0),
        at(2.0, 0.0),
        at(1.0, 0.0),
        at(2.0, 0.0),
        at(2.0, 1.0),
        at(1.0, 1.0),
    ];
    let mut mesh = EditMesh::from_polygons(&positions, &[vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![8, 9, 10, 11]]).unwrap();
    let all: Vec<_> = mesh.verts().collect();
    let (groups, centres) = groups_by_distance(&mesh, &all, 0.001, |p| p).unwrap();
    let out = merge_verts(&mut mesh, &groups, &centres).unwrap();
    mesh.validate().unwrap();
    assert_eq!(out.removed, 6, "the seam's two pairs and the laid-over square's four corners joined");
    assert_eq!((mesh.vert_count(), mesh.face_count()), (6, 2), "the laid-over square became the one under it");
    assert!(mesh.edges().any(|e| mesh.edge_faces(e).len() == 2), "the squares now share the seam");
    assert!(one_outside(&mesh), "both squares face the same way");

    let near = groups_by_distance(&shapes::cube(2.0).unwrap(), &all_verts(&shapes::cube(2.0).unwrap()), 0.5, |p| p).unwrap();
    assert!(near.0.is_empty(), "corners further apart than the distance stay apart");
    let scaled = groups_by_distance(&shapes::cube(2.0).unwrap(), &all_verts(&shapes::cube(2.0).unwrap()), 0.5, |p| p * 0.1).unwrap();
    assert_eq!(scaled.0.len(), 1, "measured where the caller places them, the shrunken corners are all within reach");
}

fn all_verts(mesh: &EditMesh) -> Vec<l3d_mesh::VertId> {
    mesh.verts().collect()
}

#[test]
fn merging_across_a_face_splits_it_where_it_would_pass_a_vertex_twice() {
    // A strip of three squares; merging the far corners of the middle square pinches it to nothing and leaves the two
    // ends joined at one vertex.
    let mut mesh = shapes::grid(3.0, 3, 1).unwrap();
    let mut middle: Vec<_> = mesh.faces().collect();
    middle.sort_by(|a, b| mesh.face_center(*a).unwrap().x.abs().total_cmp(&mesh.face_center(*b).unwrap().x.abs()));
    let corners = mesh.face_verts(middle[0]);
    let (a, c) = (corners[0], corners[2]);
    let to = mesh.position(a).unwrap();
    merge_verts(&mut mesh, &[vec![a, c]], &[to]).unwrap();
    mesh.validate().unwrap();
    assert_eq!(mesh.face_count(), 2, "the middle square went");
    assert!(mesh.faces().all(|f| mesh.face_len(f) == Some(4) || mesh.face_len(f) == Some(3)));
    for f in mesh.faces() {
        let corners = mesh.face_verts(f);
        let distinct: std::collections::HashSet<_> = corners.iter().collect();
        assert_eq!(distinct.len(), corners.len(), "no face passes a vertex twice");
    }
}

#[test]
fn any_two_vertices_of_a_sphere_merge_into_a_sound_mesh() {
    let base = shapes::ico_sphere(1.0, 1).unwrap();
    let verts = all_verts(&base);
    for (i, &a) in verts.iter().enumerate() {
        for &b in verts.iter().skip(i + 1).step_by(3) {
            let mut mesh = base.clone();
            let to = mesh.position(a).unwrap();
            merge_verts(&mut mesh, &[vec![a, b]], &[to]).unwrap();
            mesh.validate().unwrap();
            assert!(mesh.vert_count() < base.vert_count());
        }
    }
}

#[test]
fn a_merge_needs_distinct_groups_a_place_for_each_and_a_sensible_distance() {
    let mut mesh = shapes::cube(2.0).unwrap();
    let verts = all_verts(&mesh);
    let before = (mesh.vert_count(), mesh.edge_count(), mesh.face_count());
    assert!(merge_verts(&mut mesh, &[vec![verts[0], verts[1]], vec![verts[1], verts[2]]], &[Vec3::ZERO; 2]).is_err(), "a vertex in two groups");
    assert!(merge_verts(&mut mesh, &[vec![]], &[Vec3::ZERO]).is_err(), "an empty group");
    assert!(merge_verts(&mut mesh, &[vec![verts[0], verts[1]]], &[]).is_err(), "no place to merge at");
    assert!(merge_verts(&mut mesh, &[vec![verts[0], verts[1]]], &[Vec3::NAN]).is_err(), "a place that isn't a point");
    assert_eq!((mesh.vert_count(), mesh.edge_count(), mesh.face_count()), before, "refusals change nothing");
    for d in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(groups_by_distance(&mesh, &verts, d, |p| p).is_err(), "distance {d}");
    }
}

/// Marks as seams the edges whose both ends `pick` says yes to.
fn seam_where(mesh: &mut EditMesh, pick: impl Fn(Vec3, Vec3) -> bool) {
    let edges: Vec<EdgeId> =
        mesh.edges().filter(|e| mesh.edge_verts(*e).and_then(|[a, b]| Some(pick(mesh.position(a)?, mesh.position(b)?))).unwrap_or(false)).collect();
    for e in edges {
        assert!(mesh.set_seam(e, true).is_ok());
    }
}

/// The lengths of face `f`'s sides on the texture, and the angles at its corners in degrees.
fn uv_sides_and_angles(mesh: &EditMesh, f: FaceId) -> (Vec<f32>, Vec<f32>) {
    let uv = mesh.face_uvs(f).unwrap_or_default();
    let n = uv.len();
    let sides = (0..n).map(|i| uv[i].distance(uv[(i + 1) % n])).collect();
    let angles = (0..n).map(|i| (uv[(i + n - 1) % n] - uv[i]).angle_to(uv[(i + 1) % n] - uv[i]).abs().to_degrees()).collect();
    (sides, angles)
}

/// The signed area of a polygon on the texture: above zero when it runs counter-clockwise.
fn uv_area(uv: &[Vec2]) -> f32 {
    (0..uv.len()).map(|i| uv[i].perp_dot(uv[(i + 1) % uv.len()])).sum::<f32>() / 2.0
}

/// Whether `p` is strictly inside the convex polygon `uv`, which runs counter-clockwise.
fn inside(uv: &[Vec2], p: Vec2) -> bool {
    (0..uv.len()).all(|i| (uv[(i + 1) % uv.len()] - uv[i]).perp_dot(p - uv[i]) > 1e-5)
}

#[test]
fn a_cube_cut_along_its_top_and_upright_edges_lies_flat_as_a_cross_and_a_square_without_stretching() {
    let mut mesh = shapes::cube(2.0).unwrap();
    // The four edges round the top, and the four upright edges.
    seam_where(&mut mesh, |a, b| (a.y > 0.0 && b.y > 0.0) || (a.x == b.x && a.z == b.z));
    let out = unwrap(&mut mesh, 0.02).unwrap();
    assert_eq!((out.charts, out.faces, out.closed), (2, 6, 0), "the top comes off on its own and the rest opens out");
    let faces: Vec<FaceId> = mesh.faces().collect();
    let first = uv_sides_and_angles(&mesh, faces[0]).0[0];
    for &f in &faces {
        let (sides, angles) = uv_sides_and_angles(&mesh, f);
        assert!(sides.iter().all(|s| (s - first).abs() < first * 0.01), "every face is a square of one size: {sides:?}");
        assert!(angles.iter().all(|a| (a - 90.0).abs() < 1.0), "with square corners: {angles:?}");
        let uv = mesh.face_uvs(f).unwrap();
        assert!(uv_area(&uv) > 0.0, "and none turned over");
        assert!(uv.iter().all(|p| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y)), "inside the square: {uv:?}");
    }
    for &f in &faces {
        for &g in &faces {
            let centre = mesh.face_uvs(g).unwrap().iter().sum::<Vec2>() / 4.0;
            assert!(f == g || !inside(&mesh.face_uvs(f).unwrap(), centre), "no two faces lie over each other");
        }
    }
}

#[test]
fn an_open_cylinder_side_unrolls_to_a_strip_as_long_as_it_is_round() {
    let (radius, depth, segments) = (1.0, 1.5, 24);
    let mut mesh = shapes::cylinder(radius, depth, segments).unwrap();
    // The rims come off the ends, and one upright edge cuts the side open.
    let cut = mesh.position(mesh.verts().next().unwrap()).unwrap();
    seam_where(&mut mesh, |a, b| a.y == b.y || (a.x == cut.x && a.z == cut.z && b.x == cut.x && b.z == cut.z));
    let out = unwrap(&mut mesh, 0.02).unwrap();
    assert_eq!((out.charts, out.closed), (3, 0), "the two ends and the side");
    let side: Vec<FaceId> = mesh.faces().filter(|f| mesh.face_len(*f) == Some(4)).collect();
    let corners: Vec<Vec2> = side.iter().flat_map(|f| mesh.face_uvs(*f).unwrap()).collect();
    let (lo, hi) = corners.iter().fold((corners[0], corners[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let (long, short) = ((hi - lo).max_element(), (hi - lo).min_element());
    let round = segments as f32 * 2.0 * radius * (std::f32::consts::PI / segments as f32).sin();
    assert!(((long / short) - round / depth).abs() < 0.02 * round / depth, "the strip's ends are {long} by {short}");
    let ends: Vec<FaceId> = mesh.faces().filter(|f| mesh.face_len(*f) == Some(segments as usize)).collect();
    let (end, strip) = (uv_area(&mesh.face_uvs(ends[0]).unwrap()), side.iter().map(|f| uv_area(&mesh.face_uvs(*f).unwrap())).sum::<f32>());
    let surface = std::f32::consts::PI * radius * radius / (round * depth);
    assert!((end / strip - surface).abs() < 0.05 * surface, "each part keeps its size against the others");
}

#[test]
fn a_sphere_with_no_seam_is_laid_out_but_reported_as_closed() {
    let mut mesh = shapes::uv_sphere(1.0, 12, 6).unwrap();
    let out = unwrap(&mut mesh, 0.0).unwrap();
    assert_eq!((out.charts, out.closed), (1, 1), "nothing opens the sphere");
    assert_eq!(mesh.uv_face_count(), mesh.face_count(), "every face still has a place");
    let mut sphere = shapes::uv_sphere(1.0, 12, 6).unwrap();
    seam_where(&mut sphere, |a, b| a.z.abs() < 1e-6 && b.z.abs() < 1e-6 && a.x >= -1e-6 && b.x >= -1e-6);
    assert_eq!(unwrap(&mut sphere, 0.0).unwrap().closed, 0, "a seam from pole to pole opens it");
}

#[test]
fn an_unwrap_needs_faces_and_a_sensible_margin_and_a_refusal_changes_nothing() {
    let mut mesh = shapes::grid(1.0, 2, 2).unwrap();
    for margin in [-0.1, 0.3, f32::NAN] {
        assert!(unwrap(&mut mesh, margin).is_err(), "margin {margin}");
    }
    assert_eq!(mesh.uv_face_count(), 0, "nothing was laid out");
    assert!(unwrap(&mut EditMesh::new(), 0.0).is_err(), "nothing to lay out");
    unwrap(&mut mesh, 0.0).unwrap();
    let faces: Vec<FaceId> = mesh.faces().collect();
    let sizes: Vec<f32> = faces.iter().map(|f| uv_area(&mesh.face_uvs(*f).unwrap())).collect();
    assert!(sizes.iter().all(|s| (s - sizes[0]).abs() < sizes[0] * 0.01), "a flat grid keeps its squares even: {sizes:?}");
}
