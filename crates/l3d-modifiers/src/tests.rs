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

/// One square face, a unit wide, from the origin along +X and +Y.
fn square() -> l3d_mesh::EditMesh {
    let points = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
    l3d_mesh::EditMesh::from_polygons(&points, &[vec![0, 1, 2, 3]]).unwrap()
}

fn width(mesh: &l3d_mesh::EditMesh) -> f32 {
    let xs: Vec<f32> = mesh.verts().filter_map(|v| mesh.position(v)).map(|p| p.x).collect();
    xs.iter().copied().fold(f32::NEG_INFINITY, f32::max) - xs.iter().copied().fold(f32::INFINITY, f32::min)
}

#[test]
fn an_array_lines_copies_up_side_by_side_and_merging_joins_them_into_one_strip() {
    let mut a = Modifier::new("array").unwrap();
    a.set(&serde_json::json!({"count": 3})).unwrap();
    let apart = evaluate(&square(), std::slice::from_ref(&a)).unwrap();
    apart.validate().unwrap();
    assert_eq!((apart.vert_count(), apart.face_count()), (12, 3), "three copies, each with its own corners");
    assert!(width(&apart) > width(&square()) * 2.5, "each copy sits past the one before");
    assert!(apart.edges().all(|e| apart.edge_faces(e).len() == 1), "copies that touch stay apart without merging");

    a.set(&serde_json::json!({"merge": true})).unwrap();
    let strip = evaluate(&square(), std::slice::from_ref(&a)).unwrap();
    strip.validate().unwrap();
    assert_eq!(strip.face_count(), 3);
    assert!(strip.vert_count() < apart.vert_count(), "touching corners are shared");
    assert_eq!(strip.edges().filter(|e| strip.edge_faces(*e).len() == 2).count(), 2, "neighbouring copies share an edge");

    // Copies that land on each other join into one: every face they share is kept once.
    a.set(&serde_json::json!({"relative": [0, 0, 0]})).unwrap();
    let stacked = evaluate(&square(), &[a.clone()]).unwrap();
    assert_eq!((stacked.vert_count(), stacked.face_count()), (4, 1));

    a.set(&serde_json::json!({"count": 1, "relative": [1, 0, 0], "constant": [0.5, 0, 0]})).unwrap();
    assert_eq!(evaluate(&square(), &[a]).unwrap().face_count(), 1, "a count of one is the mesh alone");
}

#[test]
fn the_order_of_a_stack_changes_its_result_and_bad_array_settings_are_refused() {
    let mut array = Modifier::new("array").unwrap();
    array.set(&serde_json::json!({"count": 2, "relative": [0, 0, 0], "constant": [2, 0, 0]})).unwrap();
    let mirror = Modifier::new("mirror").unwrap();
    // Mirrored, then repeated: two mirrored pairs. Repeated, then mirrored: the pair's mirror lands beside it.
    let a = evaluate(&square(), &[mirror.clone(), array.clone()]).unwrap();
    let b = evaluate(&square(), &[array.clone(), mirror]).unwrap();
    assert_eq!(a.face_count(), 4);
    assert_eq!(b.face_count(), 4);
    assert!(width(&a) < width(&b), "the array runs over what the mirror made, so the order shows");

    let before = array.clone();
    for bad in [
        serde_json::json!({"count": 0}),
        serde_json::json!({"count": MAX_ARRAY_COUNT + 1}),
        serde_json::json!({"count": 2.5}),
        serde_json::json!({"relative": [1, 0]}),
        serde_json::json!({"constant": [1, "far", 0]}),
        serde_json::json!({"axes": [true, false, false]}),
    ] {
        assert!(array.set(&bad).is_err(), "{bad} is refused");
    }
    assert_eq!(array, before);
    assert_eq!(Modifier::from_json(&array.to_json()).unwrap(), array);
}

#[test]
fn an_array_too_large_to_make_is_refused() {
    let grid = l3d_mesh::EditMesh::from_polygons(&(0..5000).map(|i| Vec3::new(i as f32, 0.0, 0.0)).collect::<Vec<_>>(), &[]).unwrap();
    let mut a = Modifier::new("array").unwrap();
    a.set(&serde_json::json!({"count": MAX_ARRAY_COUNT})).unwrap();
    assert!(a.apply(&grid).is_err(), "five million vertices is more than an array makes");
}

fn cube_cage() -> l3d_mesh::EditMesh {
    let cube = PolyMesh::cube(2.0);
    let mut faces = Vec::new();
    let mut at = 0usize;
    for &n in &cube.face_sizes {
        faces.push(cube.face_indices[at..at + n as usize].to_vec());
        at += n as usize;
    }
    l3d_mesh::EditMesh::from_polygons(&cube.positions, &faces).unwrap()
}

fn farthest(mesh: &l3d_mesh::EditMesh) -> f32 {
    mesh.verts().filter_map(|v| mesh.position(v)).map(Vec3::length).fold(0.0, f32::max)
}

#[test]
fn subdividing_a_cube_rounds_it_inside_its_cage_and_each_level_adds_faces() {
    let cage = cube_cage();
    let mut d = Modifier::new("subdivision").unwrap();
    let mut faces = cage.face_count();
    for level in 1..=3 {
        d.set(&serde_json::json!({"level": level})).unwrap();
        let smooth = evaluate(&cage, std::slice::from_ref(&d)).unwrap();
        smooth.validate().unwrap();
        assert!(smooth.face_count() > faces, "level {level} has more faces than the level before");
        assert!(closed(&smooth), "a closed cage smooths into a closed surface");
        assert!(farthest(&smooth) < farthest(&cage), "the smooth surface pulls in from the cage's corners");
        faces = smooth.face_count();
    }
    d.set(&serde_json::json!({"level": 0})).unwrap();
    assert_eq!(evaluate(&cage, &[d.clone()]).unwrap().face_count(), cage.face_count(), "level 0 is the cage");
    let before = d.clone();
    assert!(d.set(&serde_json::json!({"level": MAX_SUBDIVISION_LEVEL + 1})).is_err());
    assert!(d.set(&serde_json::json!({"level": -1})).is_err());
    assert_eq!(d, before);
    assert_eq!(Modifier::from_json(&d.to_json()).unwrap(), d);
}

#[test]
fn a_mirrored_half_box_subdivides_as_one_smooth_piece() {
    let mut d = Modifier::new("subdivision").unwrap();
    d.set(&serde_json::json!({"level": 1})).unwrap();
    let joined = evaluate(&half_box(), &[Modifier::new("mirror").unwrap(), d.clone()]).unwrap();
    assert!(closed(&joined), "the mirror runs first, so the seam is smoothed over, not left open");
    let apart = evaluate(&half_box(), &[d]).unwrap();
    assert!(!closed(&apart), "the half box alone stays open");
}

fn z_range(mesh: &l3d_mesh::EditMesh) -> (f32, f32) {
    mesh.verts().filter_map(|v| mesh.position(v)).fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)))
}

#[test]
fn solidifying_a_square_makes_a_closed_slab_behind_it_that_faces_out() {
    let mut d = Modifier::new("solidify").unwrap();
    d.set(&serde_json::json!({"thickness": 0.2})).unwrap();
    let slab = evaluate(&square(), std::slice::from_ref(&d)).unwrap();
    slab.validate().unwrap();
    assert_eq!((slab.vert_count(), slab.face_count()), (8, 6), "two squares and a rim of four");
    assert!(closed(&slab), "the rim closes the open edges");
    let (lo, hi) = z_range(&slab);
    assert!(hi.abs() < 1e-6 && lo < -0.1, "the square stays the outside and the shell grows behind it");
    let centre = slab.verts().filter_map(|v| slab.position(v)).sum::<Vec3>() / slab.vert_count() as f32;
    assert!(slab.faces().all(|f| slab.face_normal(f).unwrap().dot(slab.face_center(f).unwrap() - centre) > 0.0), "every face of the slab faces out");

    d.set(&serde_json::json!({"offset": 1})).unwrap();
    let (lo, hi) = z_range(&evaluate(&square(), std::slice::from_ref(&d)).unwrap());
    assert!(lo.abs() < 1e-6 && hi > 0.1, "an offset of 1 grows the shell in front");

    d.set(&serde_json::json!({"rim": false})).unwrap();
    let open = evaluate(&square(), std::slice::from_ref(&d)).unwrap();
    assert_eq!(open.face_count(), 2);
    assert!(!closed(&open), "without a rim the two shells stay open");
}

#[test]
fn solidifying_a_closed_box_adds_an_inner_shell_and_no_rim() {
    let d = Modifier::new("solidify").unwrap();
    let walls = evaluate(&cube_cage(), std::slice::from_ref(&d)).unwrap();
    walls.validate().unwrap();
    assert_eq!(walls.face_count(), 12, "the box and its inside, with nothing joining them");
    assert!(closed(&walls));
    assert!(farthest(&walls) <= farthest(&cube_cage()) + 1e-5, "the walls grow inward");

    let mut d = d;
    let before = d.clone();
    assert!(d.set(&serde_json::json!({"thickness": 0.5, "offset": 2})).is_err());
    assert!(d.set(&serde_json::json!({"rim": 1})).is_err());
    assert_eq!(d, before);
    assert_eq!(Modifier::from_json(&d.to_json()).unwrap(), d);
}

fn volume(mesh: &l3d_mesh::EditMesh) -> f32 {
    let (t, _) = mesh.to_tri_mesh();
    t.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[a, b, c]| t.positions[a as usize].dot(t.positions[b as usize].cross(t.positions[c as usize])) / 6.0)
        .sum()
}

/// A box's surface as triangles, from `lo` to `hi`, facing out.
fn box_triangles(lo: Vec3, hi: Vec3) -> Vec<[Vec3; 3]> {
    let (t, _) = cube_cage().to_tri_mesh();
    let place = |p: Vec3| lo + (p + Vec3::ONE) / 2.0 * (hi - lo);
    t.indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| [a, b, c].map(|i| place(t.positions[i as usize]))).collect()
}

#[test]
fn a_box_cut_from_a_corner_of_a_cube_leaves_what_the_overlap_doesnt_take() {
    let cube = cube_cage();
    let whole = volume(&cube);
    let cutter = box_triangles(Vec3::splat(0.0), Vec3::splat(2.0));
    let apart = |op| boolean_solids(&cube, &cutter, op).unwrap();
    let (difference, union, intersect) = (apart(Operation::Difference), apart(Operation::Union), apart(Operation::Intersect));
    let (d, u, i) = (volume(&difference), volume(&union), volume(&intersect));
    assert!(i > 0.0 && d > 0.0 && d < whole && u > whole, "cutting takes some away and joining adds some");
    assert!((d + i - whole).abs() < whole * 1e-3, "what is cut away is what the two share");
    assert!((u - (whole + whole - i)).abs() < whole * 1e-3, "joining counts the shared part once");
    for mesh in [&difference, &union, &intersect] {
        mesh.validate().unwrap();
    }

    let far = box_triangles(Vec3::splat(5.0), Vec3::splat(6.0));
    assert!((volume(&boolean_solids(&cube, &far, Operation::Difference).unwrap()) - whole).abs() < 1e-4, "a cutter that misses takes nothing");
    assert_eq!(boolean_solids(&cube, &far, Operation::Intersect).unwrap().face_count(), 0, "two shapes apart share nothing");
}

#[test]
fn a_boolean_uses_the_object_the_stack_is_given_and_changes_nothing_without_one() {
    let mut b = Modifier::new("boolean").unwrap();
    let cube = cube_cage();
    assert_eq!(evaluate(&cube, std::slice::from_ref(&b)).unwrap().face_count(), cube.face_count(), "no object, no change");
    b.set(&serde_json::json!({"object": 7})).unwrap();
    assert_eq!(operands(std::slice::from_ref(&b)), vec![7]);
    let hole = box_triangles(Vec3::new(-0.5, -0.5, -2.0), Vec3::new(0.5, 0.5, 2.0));
    let given = |id: u64| (id == 7).then(|| hole.clone());
    let drilled = evaluate_with(&cube, std::slice::from_ref(&b), &given).unwrap();
    assert!((volume(&cube) - volume(&drilled) - 2.0).abs() < 1e-2, "a square hole one wide goes right through");
    assert!(evaluate_with(&cube, std::slice::from_ref(&b), &|_| None).unwrap().face_count() == cube.face_count(), "a missing object changes nothing");

    let before = b.clone();
    assert!(b.set(&serde_json::json!({"operation": "subtract"})).is_err());
    assert!(b.set(&serde_json::json!({"operation": "union", "object": 0})).is_err());
    assert_eq!(b, before);
    b.set(&serde_json::json!({"operation": "intersect", "object": null})).unwrap();
    assert!(operands(std::slice::from_ref(&b)).is_empty());
    assert_eq!(Modifier::from_json(&b.to_json()).unwrap(), b);
}
