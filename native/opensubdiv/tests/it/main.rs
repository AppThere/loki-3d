//! Refines small cages and checks the surface OpenSubdiv makes against what Catmull-Clark promises.

use l3d_opensubdiv::{Cage, Crease, MAX_LEVEL, refine, version};

const CUBE_POINTS: [[f32; 3]; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [1.0, 1.0, 1.0],
    [-1.0, 1.0, 1.0],
];
const CUBE_SIZES: [u32; 6] = [4; 6];
const CUBE_FACES: [u32; 24] = [0, 3, 2, 1, 4, 5, 6, 7, 0, 1, 5, 4, 1, 2, 6, 5, 2, 3, 7, 6, 3, 0, 4, 7];

fn cube(creases: &[Crease]) -> Cage<'_> {
    Cage { positions: &CUBE_POINTS, face_sizes: &CUBE_SIZES, face_indices: &CUBE_FACES, creases }
}

fn radius(p: &[f32; 3]) -> f32 {
    (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
}

#[test]
fn the_vendored_library_is_the_three_point_seven_release() {
    assert_eq!(version(), (3, 7, 0));
}

#[test]
fn each_level_makes_more_faces_and_pulls_the_cube_toward_a_sphere() {
    let mut faces = CUBE_SIZES.len();
    let mut spread = f32::MAX;
    for level in 1..=3 {
        let mesh = refine(&cube(&[]), level).unwrap();
        assert!(mesh.face_sizes.len() > faces, "level {level} made no more faces");
        assert!(mesh.face_sizes.iter().all(|&s| s == 4), "Catmull-Clark makes only quads");
        assert!(mesh.face_indices.iter().all(|&v| (v as usize) < mesh.positions.len()));
        // The smooth surface lies within the cage and closer to round: no point outside the cube, none left at its
        // corners, and the gap between the nearest and farthest point from the centre shrinks level by level.
        assert!(mesh.positions.iter().flatten().all(|c| c.abs() <= 1.0));
        assert!(mesh.positions.iter().all(|p| radius(p) < radius(&CUBE_POINTS[0])));
        let near = mesh.positions.iter().map(radius).fold(f32::MAX, f32::min);
        let far = mesh.positions.iter().map(radius).fold(0.0, f32::max);
        assert!(far - near < spread, "level {level} is no rounder");
        faces = mesh.face_sizes.len();
        spread = far - near;
    }
}

#[test]
fn a_hard_crease_keeps_its_edge_out_at_the_cage() {
    let smooth = refine(&cube(&[]), 3).unwrap();
    let creased = refine(&cube(&[Crease { a: 0, b: 1, sharpness: 10.0 }]), 3).unwrap();
    // The creased edge runs along y = z = -1; the smooth surface pulls away from it, the creased one stays on it.
    let reach = |m: &l3d_opensubdiv::Refined| m.positions.iter().map(|p| -p[1] - p[2]).fold(f32::MIN, f32::max);
    assert!(reach(&creased) > reach(&smooth));
}

#[test]
fn a_bad_cage_is_refused_before_it_reaches_opensubdiv() {
    let out_of_range = [0, 3, 2, 9, 4, 5, 6, 7, 0, 1, 5, 4, 1, 2, 6, 5, 2, 3, 7, 6, 3, 0, 4, 7];
    let bad_index = Cage { face_indices: &out_of_range, ..cube(&[]) };
    assert!(refine(&bad_index, 1).is_err());
    let short = Cage { face_indices: &CUBE_FACES[..20], ..cube(&[]) };
    assert!(refine(&short, 1).is_err());
    let nan = [[f32::NAN, 0.0, 0.0]; 8];
    assert!(refine(&Cage { positions: &nan, ..cube(&[]) }, 1).is_err());
    assert!(refine(&cube(&[Crease { a: 0, b: 0, sharpness: 1.0 }]), 1).is_err());
    assert!(refine(&cube(&[]), MAX_LEVEL + 1).is_err());
    assert!(refine(&Cage::default(), 1).is_err());
}

#[test]
fn a_cage_with_an_open_edge_and_a_triangle_still_refines() {
    // A square with a triangle on one side: an open border and a face that is not a quad.
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.5, 2.0, 0.0]];
    let sizes = [4, 3];
    let faces = [0, 1, 2, 3, 3, 2, 4];
    let mesh = refine(&Cage { positions: &points, face_sizes: &sizes, face_indices: &faces, creases: &[] }, 2).unwrap();
    assert!(mesh.face_sizes.len() > sizes.len());
    // Boundary corners stay sharp, so the square's outer corners are still points of the surface.
    assert!(mesh.positions.iter().any(|p| p[0] == 0.0 && p[1] == 0.0));
}
