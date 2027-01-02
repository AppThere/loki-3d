use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::TriMesh;

use crate::{
    Edit, EmptyInstance, Frame, Gizmo, Gpu, Handle, Image, MeshInstance, OrbitCamera, Overlay, RenderScene, Screen, Shading, StrokePoint, Style,
    Tool, ViewRenderer,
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

/// Draws solid faces, as a view does unless told otherwise.
fn draw(
    renderer: &mut ViewRenderer,
    width: u32,
    height: u32,
    scene: &RenderScene,
    camera: &OrbitCamera,
    style: &Style,
    overlay: &Overlay<'_>,
) -> Result<Image, String> {
    renderer.render(&Frame { width, height, scene, camera, style, shading: Shading::Solid, overlay })
}

fn sphere_scene() -> RenderScene {
    let mesh = Arc::new(TriMesh::icosphere(1.0, 3).expect("sphere"));
    RenderScene {
        meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false, carrier: None }],
        empties: Vec::new(),
        active: None,
        edit: None,
    }
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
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
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None };
    let image = draw(&mut renderer, 64, 64, &scene, &camera, &style, &overlay).expect("render");
    assert_eq!(image.rgba.len(), 64 * 64 * 4);
    let corner = pixel(&image, 0, 0);
    let centre = pixel(&image, 32, 32);
    assert!(distance(corner, centre) > 30, "centre {centre:?} should differ from corner {corner:?}");

    let empty = draw(&mut renderer, 64, 64, &RenderScene::default(), &camera, &style, &overlay).expect("render");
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
    let overlay = Overlay { strokes: &strokes, scale: 1.0, gizmo: None, knife: None };
    let image = draw(&mut renderer, 64, 64, &RenderScene::default(), &camera, &style, &overlay).expect("render");
    let background =
        draw(&mut renderer, 64, 64, &RenderScene::default(), &camera, &style, &Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None })
            .expect("render");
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
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None };
    let result = draw(&mut renderer, 0, 10, &RenderScene::default(), &OrbitCamera::default(), &Style::default(), &overlay);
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
    let scene = RenderScene { meshes: vec![at(-3.0, 1), at(0.0, 2)], empties: Vec::new(), active: None, edit: None };
    assert_eq!(scene.pick(&camera, 200, 100, cx, cy, 8.0), Some(2));
    assert_eq!(scene.pick(&camera, 200, 100, 2.0, 2.0, 8.0), None);
}

#[test]
fn a_click_near_an_empty_picks_it_unless_a_mesh_hides_it() {
    let (camera, cx, cy) = looking_down_z();
    let empty = |z: f32| EmptyInstance { id: 7, model: Mat4::from_translation(Vec3::new(0.0, 0.0, z)), selected: false, carrier: None };
    let alone = RenderScene { meshes: Vec::new(), empties: vec![empty(0.0)], active: None, edit: None };
    assert_eq!(alone.pick(&camera, 200, 100, cx + 3.0, cy + 3.0, 8.0), Some(7));
    assert_eq!(alone.pick(&camera, 200, 100, cx + 60.0, cy, 8.0), None);
    let mesh = Arc::new(TriMesh::icosphere(1.0, 2).expect("sphere"));
    let hidden = RenderScene {
        meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false, carrier: None }],
        empties: vec![empty(-3.0)],
        active: None,
        edit: None,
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
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None };
    let plain = draw(&mut renderer, 64, 64, &scene, &camera, &style, &overlay).expect("render");
    scene.meshes[0].selected = true;
    let picked = draw(&mut renderer, 64, 64, &scene, &camera, &style, &overlay).expect("render");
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
        edit: None,
    };
    let turned = scene.edited(&Edit::Rotate { axis: 1, degrees: 90.0 });
    let at = |s: &RenderScene, i: usize| s.empties[i].model.transform_point3(Vec3::ZERO);
    assert!(at(&turned, 0).distance(at(&scene, 0)) < 1e-5, "the selected object turns about its own origin");
    assert!(at(&turned, 1).distance(at(&scene, 1)) > 1.0, "its child swings round with it");
    assert_eq!(at(&turned, 2), at(&scene, 2), "what isn't selected stays put");
}

/// Pixels in a disc around the middle of a 200 × 100 view looking down −Z at the unit sphere, well inside its outline.
fn sphere_disc(image: &Image) -> Vec<[u8; 4]> {
    let mut samples = Vec::new();
    for dy in (-12i32..=12).step_by(2) {
        for dx in (-12i32..=12).step_by(2) {
            if dx * dx + dy * dy <= 144 {
                samples.push(pixel(image, (100 + dx) as u32, (50 + dy) as u32));
            }
        }
    }
    samples
}

fn shaded(renderer: &mut ViewRenderer, scene: &RenderScene, shading: Shading) -> Image {
    let (camera, _, _) = looking_down_z();
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None };
    renderer.render(&Frame { width: 200, height: 100, scene, camera: &camera, style: &Style::default(), shading, overlay: &overlay }).expect("render")
}

#[test]
fn each_shading_draws_faces_and_edges_its_own_way() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    // A coarse sphere, so there is room between its edges.
    let mut scene = sphere_scene();
    scene.meshes[0].mesh = Arc::new(TriMesh::icosphere(1.0, 1).expect("sphere"));
    let empty = sphere_disc(&shaded(&mut renderer, &RenderScene::default(), Shading::Solid));
    let disc = |renderer: &mut ViewRenderer, shading| sphere_disc(&shaded(renderer, &scene, shading));
    let (solid, wireframe, edges, xray) = (
        disc(&mut renderer, Shading::Solid),
        disc(&mut renderer, Shading::Wireframe),
        disc(&mut renderer, Shading::Edges),
        disc(&mut renderer, Shading::XRay),
    );
    let covered = |samples: &[[u8; 4]]| samples.iter().zip(&empty).filter(|(a, b)| distance(**a, **b) > 30).count();
    let change = |samples: &[[u8; 4]]| samples.iter().zip(&empty).map(|(a, b)| distance(*a, *b)).sum::<u32>();
    let total = empty.len();

    assert_eq!(covered(&solid), total, "solid faces cover the whole disc");
    let wires = covered(&wireframe);
    assert!(wires > 0 && wires < total, "a wireframe covers {wires} of {total}: its edges show, and the background between them");
    assert!(covered(&edges) > wires, "faces fill the space between the edges");
    let lum = |p: [u8; 4]| p.iter().take(3).map(|&c| u32::from(c)).sum::<u32>();
    let dark = edges.iter().zip(&solid).filter(|(e, s)| lum(**e) + 30 < lum(**s)).count();
    assert!(dark > 0 && dark < total, "{dark} of {total} pixels are darkened by edges over the faces");
    assert!(covered(&xray) > wires, "see-through faces cover more than edges alone");
    assert!(change(&xray) < change(&solid), "see-through faces let the background through");
}

#[test]
fn see_through_shading_shows_what_is_behind_a_mesh() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let front = sphere_scene();
    let mut both = front.clone();
    let mut behind = both.meshes[0].clone();
    behind.id = 2;
    behind.model = Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0));
    behind.selected = true;
    both.meshes.push(behind);
    let moved = |renderer: &mut ViewRenderer, shading| {
        let alone = sphere_disc(&shaded(renderer, &front, shading));
        let with = sphere_disc(&shaded(renderer, &both, shading));
        alone.iter().zip(&with).map(|(a, b)| distance(*a, *b)).sum::<u32>()
    };
    let solid = moved(&mut renderer, Shading::Solid);
    let xray = moved(&mut renderer, Shading::XRay);
    assert!(xray > solid + 100, "the selected sphere behind shows through see-through faces ({xray}) and not solid ones ({solid})");
}

/// A cube of side 2 at the origin in Edit mode, picking `kind`, drawn from its own polygons.
fn edited_cube(kind: l3d_mesh::ElementKind, selected: Vec<l3d_mesh::Element>) -> RenderScene {
    let polygons = Arc::new(l3d_mesh::shapes::cube(2.0).expect("cube"));
    let (mesh, _) = polygons.to_tri_mesh();
    RenderScene {
        meshes: vec![MeshInstance { id: 1, mesh: Arc::new(mesh), model: Mat4::IDENTITY, selected: false, carrier: None }],
        empties: Vec::new(),
        active: None,
        edit: Some(crate::EditOverlay { object: 1, mesh: polygons, model: Mat4::IDENTITY, kind, selected }),
    }
}

/// Where a world point is drawn in the 200 × 100 view [`looking_down_z`] gives.
fn on_screen(camera: &OrbitCamera, p: Vec3) -> Vec2 {
    crate::pick::screen_projection(camera, 200, 100)(p).expect("in front of the camera")
}

#[test]
fn edit_mode_picks_the_element_under_the_pointer_unless_a_face_hides_it() {
    use l3d_mesh::{Element, ElementKind};
    let (camera, cx, cy) = looking_down_z();
    let centre = Vec2::new(cx, cy);
    let corner = |scene: &RenderScene, e: Element| match e {
        Element::Vertex(v) => scene.edit.as_ref().and_then(|edit| edit.mesh.position(v)),
        _ => None,
    };

    let vertices = edited_cube(ElementKind::Vertex, Vec::new());
    let front = on_screen(&camera, Vec3::new(1.0, 1.0, 1.0));
    let picked = vertices.pick_element(&camera, 200, 100, front + Vec2::splat(2.0), 8.0, false).expect("a corner");
    assert!(corner(&vertices, picked).is_some_and(|p| p.distance(Vec3::ONE) < 1e-4), "the nearest corner drawn there");
    // A back corner is drawn inside the front face, which hides it until the view is see-through.
    let back = on_screen(&camera, Vec3::new(1.0, 1.0, -1.0));
    assert_eq!(vertices.pick_element(&camera, 200, 100, back, 4.0, false), None);
    let seen = vertices.pick_element(&camera, 200, 100, back, 4.0, true).expect("seen through");
    assert!(corner(&vertices, seen).is_some_and(|p| p.z < 0.0));
    assert_eq!(vertices.pick_element(&camera, 200, 100, Vec2::new(2.0, 2.0), 8.0, true), None, "nothing near the view's corner");

    let faces = edited_cube(ElementKind::Face, Vec::new());
    let Some(Element::Face(face)) = faces.pick_element(&camera, 200, 100, centre, 8.0, false) else { panic!("no face under the middle") };
    let normal = faces.edit.as_ref().and_then(|e| e.mesh.face_normal(face)).expect("normal");
    assert!(normal.z > 0.9, "the face toward the camera, not the one behind it");

    let edges = edited_cube(ElementKind::Edge, Vec::new());
    let top = on_screen(&camera, Vec3::new(0.0, 1.0, 1.0));
    let Some(Element::Edge(edge)) = edges.pick_element(&camera, 200, 100, top + Vec2::new(0.0, 1.0), 6.0, false) else { panic!("no edge") };
    let ends = edges.edit.as_ref().and_then(|e| e.mesh.edge_verts(edge).map(|ends| ends.map(|v| e.mesh.position(v)))).expect("ends");
    assert!(ends.iter().all(|p| p.is_some_and(|p| p.y > 0.0 && p.z > 0.0)), "the front top edge");
}

#[test]
fn edit_mode_draws_a_selected_element_bigger_and_in_the_selection_colour() {
    use l3d_mesh::{Element, ElementKind};
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let (camera, _, _) = looking_down_z();
    let style = Style::default();
    let overlay = Overlay { strokes: &[], scale: 1.0, gizmo: None, knife: None };
    let plain = edited_cube(ElementKind::Vertex, Vec::new());
    let corner = plain.edit.as_ref().and_then(|e| e.mesh.verts().find(|v| e.mesh.position(*v) == Some(Vec3::ONE))).expect("corner");
    let chosen = edited_cube(ElementKind::Vertex, vec![Element::Vertex(corner)]);
    let before = draw(&mut renderer, 200, 100, &plain, &camera, &style, &overlay).expect("render");
    let after = draw(&mut renderer, 200, 100, &chosen, &camera, &style, &overlay).expect("render");
    let at = on_screen(&camera, Vec3::ONE);
    let changed = |x: f32, y: f32| distance(pixel(&before, x as u32, y as u32), pixel(&after, x as u32, y as u32)) > 30;
    // Three pixels out from the corner is past an unselected mark's edge and inside a selected one's.
    assert!(changed(at.x + 3.0, at.y + 3.0), "the selected corner's mark is drawn bigger, in another colour");
    let (cx, cy) = (100.0, 50.0);
    assert!(!changed(cx, cy), "the middle of the face, away from the corner, is drawn as it was");
}

#[test]
fn dragging_in_edit_mode_moves_only_the_selected_elements_until_the_drag_ends() {
    use l3d_mesh::{Element, ElementKind};
    let mut scene = edited_cube(ElementKind::Face, Vec::new());
    let top = scene.edit.as_ref().and_then(|e| e.mesh.faces().find(|f| e.mesh.face_normal(*f).is_some_and(|n| n.y > 0.9))).expect("a top face");
    if let Some(edit) = &mut scene.edit {
        edit.selected = vec![Element::Face(top)];
    }
    scene.active = scene.edit.as_ref().and_then(crate::EditOverlay::frame);
    let frame = scene.active.expect("handles for the selected face");
    assert!(frame.transform_point3(Vec3::ZERO).distance(Vec3::Y) < 1e-4, "the handles sit in the middle of the top face");

    let moved = scene.edited(&crate::Edit::Move(Vec3::Y));
    let edit = moved.edit.as_ref().expect("still editing");
    let heights: Vec<f32> = edit.mesh.verts().filter_map(|v| edit.mesh.position(v)).map(|p| p.y).collect();
    assert_eq!(heights.iter().filter(|y| **y > 1.5).count(), 4, "the top face's corners rise: {heights:?}");
    assert_eq!(heights.iter().filter(|y| **y < -0.5).count(), 4, "the bottom ones stay");
    let (_, hi) = moved.meshes[0].mesh.bounds().expect("a mesh");
    assert!(hi.y > 1.5, "the drawn mesh shows the move too");
    let (_, before) = scene.meshes[0].mesh.bounds().expect("a mesh");
    assert!(before.y < 1.5, "the scene the drag started from is left as it was");
}
