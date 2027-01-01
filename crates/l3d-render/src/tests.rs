use std::sync::Arc;

use glam::{Mat4, Vec3};
use l3d_mesh::TriMesh;

use crate::{EmptyInstance, Gpu, MeshInstance, OrbitCamera, Overlay, RenderScene, StrokePoint, Style, ViewRenderer};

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
    RenderScene { meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false }], empties: Vec::new() }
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
    let overlay = Overlay { strokes: &[], scale: 1.0 };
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
    let overlay = Overlay { strokes: &strokes, scale: 1.0 };
    let image = renderer.render(64, 64, &RenderScene::default(), &camera, &style, &overlay).expect("render");
    let background = renderer.render(64, 64, &RenderScene::default(), &camera, &style, &Overlay { strokes: &[], scale: 1.0 }).expect("render");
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
    let overlay = Overlay { strokes: &[], scale: 1.0 };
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
    let at = |z: f32, id| MeshInstance { id, mesh: Arc::clone(&mesh), model: Mat4::from_translation(Vec3::new(0.0, 0.0, z)), selected: false };
    // The far sphere is listed first, so the pick has to compare distances rather than take the first it meets.
    let scene = RenderScene { meshes: vec![at(-3.0, 1), at(0.0, 2)], empties: Vec::new() };
    assert_eq!(scene.pick(&camera, 200, 100, cx, cy, 8.0), Some(2));
    assert_eq!(scene.pick(&camera, 200, 100, 2.0, 2.0, 8.0), None);
}

#[test]
fn a_click_near_an_empty_picks_it_unless_a_mesh_hides_it() {
    let (camera, cx, cy) = looking_down_z();
    let empty = |z: f32| EmptyInstance { id: 7, model: Mat4::from_translation(Vec3::new(0.0, 0.0, z)), selected: false };
    let alone = RenderScene { meshes: Vec::new(), empties: vec![empty(0.0)] };
    assert_eq!(alone.pick(&camera, 200, 100, cx + 3.0, cy + 3.0, 8.0), Some(7));
    assert_eq!(alone.pick(&camera, 200, 100, cx + 60.0, cy, 8.0), None);
    let mesh = Arc::new(TriMesh::icosphere(1.0, 2).expect("sphere"));
    let hidden = RenderScene { meshes: vec![MeshInstance { id: 1, mesh, model: Mat4::IDENTITY, selected: false }], empties: vec![empty(-3.0)] };
    assert_eq!(hidden.pick(&camera, 200, 100, cx, cy, 8.0), Some(1));
}

#[test]
fn a_selected_mesh_is_drawn_in_another_colour() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = ViewRenderer::new(gpu);
    let style = Style::default();
    let (camera, _, _) = looking_down_z();
    let mut scene = sphere_scene();
    let overlay = Overlay { strokes: &[], scale: 1.0 };
    let plain = renderer.render(64, 64, &scene, &camera, &style, &overlay).expect("render");
    scene.meshes[0].selected = true;
    let picked = renderer.render(64, 64, &scene, &camera, &style, &overlay).expect("render");
    assert!(distance(pixel(&plain, 32, 32), pixel(&picked, 32, 32)) > 30);
}
