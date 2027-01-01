use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::TriMesh;

use crate::{
    Edit, EmptyInstance, Gizmo, Gpu, Handle, MeshInstance, OrbitCamera, Overlay, RenderScene, Screen, StrokePoint, Style, Tool, ViewRenderer,
};

fn gpu() -> Option<Arc<Gpu>> {
    match Gpu::shared() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU here ({e})");
            None
        }
    }
}

fn sphere_scene() -> RenderScene {
    let mesh = Arc::new(TriMesh::icosphere(1.0, 3).expect("sphere"));
    RenderScene {
        meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false, carrier: None }],
        empties: Vec::new(),
        active: None,
    }
}

fn pixel(image: &crate::Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2], image.rgba[i + 3]]
}

fn distance(a: [u8; 4], b: [u8; 4]) -> u32 {
    a.iter().zip(b).take(3).map(|(x, y)| u32::from(x.abs_diff(y))).sum()
}

#[test]
fn camera_orbit_keeps_distance_and_dolly_moves_closer() {
    let mut camera = OrbitCamera::default();
    let before = camera.eye().distance(camera.target);
    camera.orbit(120.0, -40.0);
    assert!((camera.eye().distance(camera.target) - before).abs() < 1e-3);
    camera.dolly(0.5);
    assert!(camera.eye().distance(camera.target) < before);
    camera.orbit(0.0, 100_000.0);
    assert!(camera.eye().is_finite(), "pitch stays short of the poles");
}

#[test]
fn framing_puts_the_whole_object_in_view() {
    let mut camera = OrbitCamera::default();
    camera.frame(Vec3::new(10.0, 2.0, -4.0), 3.0, 1.5);
    let clip = camera.view_projection(1.5) * Vec3::new(13.0, 2.0, -4.0).extend(1.0);
    let ndc = clip.truncate() / clip.w;
    assert!(ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0);
}

#[test]
fn a_sphere_is_drawn_over_the_background() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let style = Style::default();
    let mut camera = OrbitCamera::default();
    let scene = sphere_scene();
    if let Some((c, r)) = scene.bounds() {
        camera.frame(c, r, 1.0);
    }
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None };
    let image = renderer.render(64, 64, &scene, &camera, &style, &overlay).expect("render");
    assert_eq!(image.rgba.len(), 64 * 64 * 4);
    let corner = pixel(&image, 0, 0);
    let centre = pixel(&image, 32, 32);
    assert!(distance(corner, centre) > 30, "centre {centre:?} should differ from corner {corner:?}");

    let empty = renderer.render(64, 64, &RenderScene::default(), &camera, &style, &overlay).expect("render");
    assert!(distance(pixel(&empty, 32, 32), centre) > 30, "without the sphere the centre changes");
}

#[test]
fn a_pen_stroke_is_wider_where_pressed_harder() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let style = Style::default();
    let camera = OrbitCamera::default();
    let line = |y: f32, pressure: f32| (8..=56).map(|x| StrokePoint { x: x as f32, y, pressure, tilt: None }).collect::<Vec<_>>();
    let strokes = vec![line(16.0, 0.1), line(48.0, 1.0)];
    let overlay = Overlay { strokes: &strokes, scale: 1.0, gizmo: None };
    let image = renderer.render(64, 64, &RenderScene::default(), &camera, &style, &overlay).expect("render");
    let background =
        renderer.render(64, 64, &RenderScene::default(), &camera, &style, &Overlay { strokes: &[], scale: 1.0, gizmo: None }).expect("render");
    let covered = |y0: u32, y1: u32| (y0..y1).filter(|&y| distance(pixel(&image, 32, y), pixel(&background, 32, y)) > 20).count();
    let light = covered(4, 30);
    let heavy = covered(34, 62);
    assert!(light > 0, "the light stroke shows");
    assert!(heavy > light, "heavy {heavy} rows should be more than light {light}");
}

#[test]
fn a_view_too_big_for_the_gpu_is_refused() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None };
    let result = renderer.render(0, 10, &RenderScene::default(), &OrbitCamera::default(), &Style::default(), &overlay);
    assert!(result.is_err());
}

/// A camera looking straight down −Z at the origin from 6 units away, and the pixel at the middle of a 200 × 100 view.
fn looking_down_z() -> (OrbitCamera, f32, f32) {
    (OrbitCamera { yaw: 0.0, pitch: 0.0, ..OrbitCamera::default() }, 100.0, 50.0)
}

#[test]
fn a_click_picks_the_nearest_object_under_it_and_nothing_beside_it() {
    let (camera, cx, cy) = looking_down_z();
    let mesh = Arc::new(TriMesh::icosphere(1.0, 2).expect("sphere"));
    let at = |z: f32, id| MeshInstance {
        id,
        mesh: Arc::clone(&mesh),
        model: Mat4::from_translation(Vec3::new(0.0, 0.0, z)),
        selected: false,
        carrier: None,
    };
    // The far sphere is listed first, so the pick has to compare distances rather than take the first it meets.
    let scene = RenderScene { meshes: vec![at(-3.0, 1), at(0.0, 2)], empties: Vec::new(), active: None };
    assert_eq!(scene.pick(&camera, 200, 100, cx, cy, 8.0), Some(2));
    assert_eq!(scene.pick(&camera, 200, 100, 2.0, 2.0, 8.0), None);
}

#[test]
fn a_click_near_an_empty_picks_it_unless_a_mesh_hides_it() {
    let (camera, cx, cy) = looking_down_z();
    let empty = |z: f32| EmptyInstance { id: 7, model: Mat4::from_translation(Vec3::new(0.0, 0.0, z)), selected: false, carrier: None };
    let alone = RenderScene { meshes: Vec::new(), empties: vec![empty(0.0)], active: None };
    assert_eq!(alone.pick(&camera, 200, 100, cx + 3.0, cy + 3.0, 8.0), Some(7));
    assert_eq!(alone.pick(&camera, 200, 100, cx + 60.0, cy, 8.0), None);
    let mesh = Arc::new(TriMesh::icosphere(1.0, 2).expect("sphere"));
    let hidden = RenderScene {
        meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false, carrier: None }],
        empties: vec![empty(-3.0)],
        active: None,
    };
    assert_eq!(hidden.pick(&camera, 200, 100, cx, cy, 8.0), Some(1));
}

#[test]
fn a_selected_mesh_is_drawn_in_another_colour() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let style = Style::default();
    let (camera, _, _) = looking_down_z();
    let mut scene = sphere_scene();
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None };
    let plain = renderer.render(64, 64, &scene, &camera, &style, &overlay).expect("render");
    scene.meshes[0].selected = true;
    let picked = renderer.render(64, 64, &scene, &camera, &style, &overlay).expect("render");
    assert!(distance(pixel(&plain, 32, 32), pixel(&picked, 32, 32)) > 30);
}

/// The middle of a handle's shape on screen, and the way it points.
fn handle_at(gizmo: &Gizmo, screen: &Screen<'_>, handle: Handle) -> Option<(Vec2, Vec2)> {
    let shapes = gizmo.shapes(screen);
    let (_, points) = shapes.iter().find(|(h, _)| *h == handle)?;
    let (a, b) = (*points.first()?, *points.last()?);
    Some(((a + b) / 2.0, (b - a).normalize_or_zero()))
}

#[test]
fn dragging_a_move_handle_slides_along_its_axis_alone() {
    let camera = OrbitCamera::default();
    let screen = Screen { camera: &camera, width: 400, height: 300, scale: 1.0 };
    let gizmo = Gizmo::new(Tool::Move, Mat4::IDENTITY).expect("a move tool has handles");
    let (mid, out) = handle_at(&gizmo, &screen, Handle::Axis(0)).expect("the X handle is on screen");
    assert_eq!(gizmo.hit(&screen, mid), Some(Handle::Axis(0)));
    assert_eq!(gizmo.hit(&screen, mid + Vec2::new(0.0, 40.0).rotate(out) * 3.0), None, "far off the handle takes nothing");
    let Some(Edit::Move(by)) = gizmo.drag(Handle::Axis(0), &screen, mid, mid + out * 40.0, None) else { panic!("a move drag moves") };
    assert!(by.x > 0.0 && by.y == 0.0 && by.z == 0.0, "dragging out along X moves along +X only, got {by}");
    assert_eq!(gizmo.edited(&Edit::Move(by)).origin, by, "the handles go with what they move");
}

#[test]
fn dragging_a_ring_turns_about_its_axis_the_way_the_pointer_goes_round() {
    let (camera, cx, cy) = looking_down_z();
    let screen = Screen { camera: &camera, width: 200, height: 100, scale: 1.0 };
    let gizmo = Gizmo::new(Tool::Rotate, Mat4::IDENTITY).expect("a turn tool has handles");
    let c = Vec2::new(cx, cy);
    let r = 30.0;
    // Seen from +Z, the Z axis points at the viewer: going round anticlockwise on screen is a positive turn.
    let quarter = gizmo.drag(Handle::Axis(2), &screen, c + Vec2::new(r, 0.0), c + Vec2::new(0.0, -r), None);
    let Some(Edit::Rotate { axis: 2, degrees }) = quarter else { panic!("a ring drag turns, got {quarter:?}") };
    assert!(degrees > 80.0 && degrees < 100.0, "a quarter of the way round turns about a quarter, got {degrees}");
    let half = gizmo.drag(Handle::Axis(2), &screen, c + Vec2::new(r, 0.0), c + Vec2::new(-r, -1.0), quarter);
    let three = gizmo.drag(Handle::Axis(2), &screen, c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), half);
    let Some(Edit::Rotate { degrees: further, .. }) = three else { panic!("the drag goes on turning") };
    assert!(further > 180.0, "going on round past half a turn keeps turning the same way, got {further}");
}

#[test]
fn dragging_a_scale_handle_stretches_one_axis_and_never_flattens_it() {
    let camera = OrbitCamera::default();
    let screen = Screen { camera: &camera, width: 400, height: 300, scale: 1.0 };
    let turned = Mat4::from_rotation_y(0.5);
    let gizmo = Gizmo::new(Tool::Scale, turned).expect("a scale tool has handles");
    assert!(gizmo.axes[0].distance(turned.transform_vector3(Vec3::X)) < 1e-5, "scale handles follow the object's own axes");
    let (mid, out) = handle_at(&gizmo, &screen, Handle::Axis(1)).expect("the Y handle is on screen");
    let Some(Edit::Scale(f)) = gizmo.drag(Handle::Axis(1), &screen, mid, mid + out * 30.0, None) else { panic!("a scale drag scales") };
    assert!(f.y > 1.0 && f.x == 1.0 && f.z == 1.0, "dragging out along Y stretches Y alone, got {f}");
    let Some(Edit::Scale(past)) = gizmo.drag(Handle::Axis(1), &screen, mid, mid - out * 200.0, None) else { panic!("a scale drag scales") };
    assert!(past.y > 0.0, "dragging past the middle leaves the object thin, not flattened or flipped, got {past}");
    let Some((c, _)) = handle_at(&gizmo, &screen, Handle::Centre) else { panic!("the middle square is on screen") };
    assert_eq!(gizmo.hit(&screen, c), Some(Handle::Centre));
    let Some(Edit::Scale(even)) = gizmo.drag(Handle::Centre, &screen, c + Vec2::new(10.0, 0.0), c + Vec2::new(20.0, 0.0), None) else {
        panic!("the middle square scales")
    };
    assert!(even.x > 1.0 && even.x == even.y && even.y == even.z, "the middle square scales evenly, got {even}");
}

#[test]
fn an_edit_carries_children_with_the_selected_object_they_hang_from() {
    let parent = Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0));
    let child = parent * Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
    let empty = |id, model, carrier| EmptyInstance { id, model, selected: false, carrier };
    let scene = RenderScene {
        meshes: Vec::new(),
        empties: vec![empty(1, parent, Some(parent)), empty(2, child, Some(parent)), empty(3, Mat4::IDENTITY, None)],
        active: Some(parent),
    };
    let turned = scene.edited(&Edit::Rotate { axis: 1, degrees: 90.0 });
    let at = |s: &RenderScene, i: usize| s.empties[i].model.transform_point3(Vec3::ZERO);
    assert!(at(&turned, 0).distance(at(&scene, 0)) < 1e-5, "the selected object turns about its own origin");
    assert!(at(&turned, 1).distance(at(&scene, 1)) > 1.0, "its child swings round with it");
    assert_eq!(at(&turned, 2), at(&scene, 2), "what isn't selected stays put");
}
