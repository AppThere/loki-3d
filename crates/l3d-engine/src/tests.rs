use serde_json::json;

use super::*;
use l3d_core::{Quat, Vec3};

#[test]
fn an_added_object_is_listed_and_can_be_deleted() {
    let mut s = Session::new();
    let added = s.call("engine.execute", &json!({"command": "object.addEmpty", "params": {"name": "Pivot"}})).unwrap();
    let listed = s.call("scene.objects", &json!({})).unwrap();
    assert_eq!(listed[0]["name"], "Pivot");
    s.call("engine.execute", &json!({"command": "object.delete", "params": {"id": added["id"]}})).unwrap();
    assert_eq!(s.call("scene.objects", &json!({})).unwrap(), json!([]));
}

#[test]
fn a_mode_that_is_not_built_is_refused_with_its_reason() {
    let mut s = Session::new();
    let err = s.call("engine.execute", &json!({"command": "mode.sculpt"})).unwrap_err();
    assert!(err.contains("isn't built"), "{err}");
    assert_eq!(s.mode(), Mode::Object, "a refused command changes nothing");
    let listed = s.call("engine.commands", &json!({})).unwrap();
    let sculpt = listed.as_array().unwrap().iter().find(|c| c["id"] == "mode.sculpt").unwrap();
    assert_eq!(sculpt["enabled"], false);
    assert!(sculpt["disabled_reason"].is_string());
}

#[test]
fn bad_calls_are_errors() {
    let mut s = Session::new();
    assert!(s.call("no.such.method", &json!({})).is_err());
    assert!(s.call("engine.execute", &json!({})).is_err());
    assert!(s.call("engine.execute", &json!({"command": "no.such.command"})).is_err());
    assert!(s.call("engine.execute", &json!({"command": "object.addEmpty", "params": [1, 2]})).is_err());
}

#[test]
fn a_smooth_cube_takes_its_level_and_refuses_one_past_the_limit() {
    let mut s = Session::new();
    let add = |s: &mut Session, level: u64| s.call("engine.execute", &json!({"command": "object.addSmoothCube", "params": {"level": level}}));
    let coarse = add(&mut s, 1).unwrap();
    let fine = add(&mut s, 3).unwrap();
    assert!(fine["triangles"].as_u64() > coarse["triangles"].as_u64());
    assert!(add(&mut s, 7).is_err());
    assert_eq!(s.call("scene.objects", &json!({})).unwrap().as_array().map(Vec::len), Some(2));
}

mod views {
    use serde_json::{Value, json};

    use crate::input::{self, Device, InputSample, Phase};
    use crate::{Session, viewport};

    fn attach(s: &mut Session) -> u64 {
        s.call("viewport.attach", &json!({"width": 200, "height": 100, "scale": 2.0})).unwrap()["viewport"].as_u64().unwrap()
    }

    fn camera(s: &mut Session, view: u64) -> Value {
        s.call("viewport.camera", &json!({"viewport": view})).unwrap()
    }

    fn send(view: u64, samples: &[InputSample]) {
        let bytes: Vec<u8> = samples.iter().flat_map(InputSample::to_bytes).collect();
        viewport::input(view, &bytes).unwrap();
    }

    fn at(device: Device, phase: Phase, x: f32, y: f32, buttons: u32, time_ms: u64) -> InputSample {
        let mut s = InputSample::new(if device == Device::Touch { 7 } else { 1 }, device, phase, x, y);
        s.buttons = buttons;
        s.pressure = 0.6;
        s.time_ns = time_ms * 1_000_000;
        s
    }

    #[test]
    fn packed_samples_round_trip_and_bad_ones_are_refused() {
        let mut sample = InputSample::new(3, Device::Pen, Phase::Move, 10.5, 20.25);
        (sample.pressure, sample.tilt_x, sample.tilt_y, sample.time_ns, sample.flags) = (0.4, 30.0, -12.0, 123_456_789, input::COALESCED);
        let parsed = InputSample::parse_all(&sample.to_bytes()).unwrap();
        assert_eq!(parsed, vec![sample]);

        assert!(InputSample::parse_all(&[0u8; 10]).is_err(), "a part sample is refused");
        let mut bad = sample.to_bytes();
        bad[4] = 9;
        assert!(InputSample::parse_all(&bad).is_err(), "an unknown device is refused");
        let mut nan = sample.to_bytes();
        nan[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(InputSample::parse_all(&nan).is_err(), "a reading that isn't a number is refused");
    }

    #[test]
    fn a_mouse_drag_orbits_and_the_wheel_dollies() {
        let mut s = Session::new();
        let view = attach(&mut s);
        let before = camera(&mut s, view);
        send(view, &[at(Device::Mouse, Phase::Down, 50.0, 50.0, input::PRIMARY, 0), at(Device::Mouse, Phase::Move, 150.0, 50.0, input::PRIMARY, 16)]);
        let turned = camera(&mut s, view);
        assert_ne!(turned["yaw"], before["yaw"]);
        assert_eq!(turned["distance"], before["distance"]);

        let mut wheel = at(Device::Mouse, Phase::Scroll, 50.0, 50.0, 0, 32);
        wheel.scroll_y = -3.0;
        send(view, &[wheel]);
        assert!(camera(&mut s, view)["distance"].as_f64() < turned["distance"].as_f64(), "scrolling up moves closer");
    }

    #[test]
    fn a_touch_near_a_pen_is_taken_for_a_palm() {
        let mut s = Session::new();
        let view = attach(&mut s);
        send(view, &[at(Device::Pen, Phase::Hover, 10.0, 10.0, 0, 0)]);
        let before = camera(&mut s, view);
        send(view, &[at(Device::Touch, Phase::Down, 50.0, 50.0, 0, 100), at(Device::Touch, Phase::Move, 150.0, 50.0, 0, 116)]);
        assert_eq!(camera(&mut s, view)["yaw"], before["yaw"], "the palm moved nothing");

        send(view, &[at(Device::Touch, Phase::Down, 50.0, 50.0, 0, 2000), at(Device::Touch, Phase::Move, 150.0, 50.0, 0, 2016)]);
        assert_ne!(camera(&mut s, view)["yaw"], before["yaw"], "a finger long after the pen orbits");
    }

    #[test]
    fn the_pen_test_keeps_strokes_and_reads_pressure_and_tilt() {
        let mut s = Session::new();
        let view = attach(&mut s);
        s.call("engine.execute", &json!({"command": "view.penTest", "params": {"on": true}})).unwrap();
        let mut samples = vec![at(Device::Pen, Phase::Down, 10.0, 10.0, input::PRIMARY, 0)];
        for i in 1..10u64 {
            let mut m = at(Device::Pen, Phase::Move, 10.0 + i as f32 * 5.0, 10.0, input::PRIMARY, i * 4);
            (m.pressure, m.tilt_x) = (0.9, 35.0);
            samples.push(m);
        }
        let mut up = at(Device::Pen, Phase::Up, 60.0, 10.0, 0, 44);
        up.tilt_x = 35.0;
        samples.push(up);
        let before = camera(&mut s, view);
        send(view, &samples);
        let stats = s.call("viewport.stats", &json!({"viewport": view})).unwrap();
        assert_eq!(stats["strokes"], 1);
        assert!(stats["pen"]["tilt_x"].as_f64() > Some(0.0));
        assert!(stats["pen"]["rate_hz"].as_f64() > Some(100.0), "4 ms apart reads as a fast pen: {}", stats["pen"]);
        assert_eq!(camera(&mut s, view), before, "drawing doesn't move the camera");

        s.call("engine.execute", &json!({"command": "view.clearPenTest"})).unwrap();
        assert_eq!(s.call("viewport.stats", &json!({"viewport": view})).unwrap()["strokes"], 0);
    }

    #[test]
    fn view_commands_need_a_view_and_framing_fits_the_scene() {
        let mut s = Session::new();
        assert!(s.call("engine.execute", &json!({"command": "view.frameAll"})).is_err());
        let added = s.call("engine.execute", &json!({"command": "object.addSphere", "params": {"radius": 20.0, "detail": 2}})).unwrap();
        assert!(added["triangles"].as_u64() > Some(100));
        let view = attach(&mut s);
        let before = camera(&mut s, view);
        s.call("engine.execute", &json!({"command": "view.frameAll"})).unwrap();
        assert!(camera(&mut s, view)["distance"].as_f64() > before["distance"].as_f64(), "a big sphere pushes the camera back");

        assert!(s.call("engine.execute", &json!({"command": "object.addSphere", "params": {"detail": 9}})).is_err());
        assert_eq!(s.call("scene.objects", &json!({})).unwrap()[0]["kind"], "mesh");
    }

    #[test]
    fn a_detached_view_takes_no_more_input() {
        let mut s = Session::new();
        let view = attach(&mut s);
        s.call("viewport.detach", &json!({"viewport": view})).unwrap();
        assert!(viewport::input(view, &[]).is_err());
        let other = attach(&mut s);
        drop(s);
        assert!(viewport::frame(other).is_err(), "closing the session closes its views");
    }

    #[test]
    fn a_view_draws_only_when_something_changed() {
        if let Err(e) = l3d_render::Gpu::shared() {
            eprintln!("skipped: no GPU here ({e})");
            return;
        }
        let mut s = Session::new();
        s.call("engine.execute", &json!({"command": "object.addSphere"})).unwrap();
        let view = attach(&mut s);
        let first = viewport::frame(view).unwrap().expect("the first frame draws");
        assert_eq!((first.width, first.height), (200, 100));
        assert!(viewport::frame(view).unwrap().is_none(), "nothing changed, so nothing is drawn");
        s.call("engine.execute", &json!({"command": "view.orbit", "params": {"yaw": 30.0}})).unwrap();
        let turned = viewport::frame(view).unwrap().expect("an orbit draws a new frame");
        assert_ne!(turned.rgba, first.rgba);
        let stats = s.call("viewport.stats", &json!({"viewport": view})).unwrap();
        assert_eq!(stats["frames"], 2);
        assert!(stats["gpu"].is_string());
    }

    #[test]
    fn a_view_without_a_window_surface_keeps_handing_back_frames() {
        let mut s = Session::new();
        let view = attach(&mut s);
        assert_eq!(viewport::present(view), Ok(None), "no surface, so the front end is told to read frames back");
        assert!(viewport::detach_surface(view).is_none());
        if l3d_render::Gpu::shared().is_ok() {
            assert!(viewport::frame(view).unwrap().is_some(), "asking to present took nothing from the next frame");
        }
        s.call("viewport.detach", &json!({"viewport": view})).unwrap();
        assert!(viewport::present(view).is_err(), "a closed view can't present");
    }
}

#[test]
fn a_document_saved_as_gltf_opens_with_its_objects_placed_and_parented() {
    let mut s = Session::new();
    let pivot = s.add_empty(Some("Pivot"));
    let cube = s.add_mesh("Cube".into(), l3d_modifiers::smooth_cube(2.0, 1).unwrap());
    // Tip is added after the cube but holds it, so a file that kept the scene's order would list a child first.
    let moved = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation: Quat::from_rotation_y(0.7), scale: Vec3::splat(0.5) };
    let tip = s.scene.add("Tip", ObjectKind::Empty, moved);
    s.scene.set_parent(tip, Some(pivot)).unwrap();
    s.scene.set_parent(cube, Some(tip)).unwrap();
    let world = s.scene.world_matrix(cube).unwrap();
    let triangles = s.meshes[&cube].triangle_count();

    let (bytes, warnings) = s.save_gltf().unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut opened = Session::new();
    opened.open_gltf(&bytes).unwrap();
    let by_name = |n: &str| opened.scene.objects().iter().find(|o| o.name == n).unwrap().clone();
    assert_eq!(by_name("Cube").parent, Some(by_name("Tip").id));
    assert_eq!(by_name("Tip").parent, Some(by_name("Pivot").id));
    let back = opened.scene.world_matrix(by_name("Cube").id).unwrap();
    assert!(back.abs_diff_eq(world, 1e-5), "the cube moved: {back} against {world}");
    assert_eq!(opened.meshes[&by_name("Cube").id].triangle_count(), triangles);

    // Saved again, a deleted object is gone and the rest keep their places.
    let tip = by_name("Tip").id;
    opened.execute("object.delete", &json!({"id": tip.get()})).unwrap();
    let (again, _) = opened.save_gltf().unwrap();
    let mut reopened = Session::new();
    reopened.open_gltf(&again).unwrap();
    let names: Vec<_> = reopened.scene.objects().iter().map(|o| o.name.clone()).collect();
    assert!(!names.contains(&"Tip".to_owned()) && names.contains(&"Cube".to_owned()), "{names:?}");
}

#[test]
fn a_file_that_is_not_gltf_leaves_the_document_as_it_was() {
    let mut s = Session::new();
    s.add_empty(Some("Kept"));
    assert!(s.open_gltf(b"not a model").is_err());
    assert_eq!(s.scene.objects().len(), 1);
}

#[test]
fn a_document_saved_as_usd_opens_the_same_in_each_form() {
    let mut s = Session::new();
    let moved = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation: Quat::from_rotation_y(0.7), scale: Vec3::splat(0.5) };
    let pivot = s.scene.add("Pivot", ObjectKind::Empty, moved);
    let cube = s.add_mesh("Cube".into(), l3d_modifiers::smooth_cube(2.0, 1).unwrap());
    s.scene.set_parent(cube, Some(pivot)).unwrap();
    let world = s.scene.world_matrix(cube).unwrap();
    let triangles = s.meshes[&cube].triangle_count();
    for format in [UsdFormat::Usda, UsdFormat::Usdc, UsdFormat::Usdz] {
        let (bytes, warnings) = s.save_usd(format).unwrap();
        assert!(warnings.is_empty(), "{format:?}: {warnings:?}");
        let mut opened = Session::new();
        opened.open_usd(&bytes).unwrap();
        let by_name = |n: &str| opened.scene.objects().iter().find(|o| o.name == n).unwrap().clone();
        assert_eq!(by_name("Cube").parent, Some(by_name("Pivot").id), "{format:?}");
        let back = opened.scene.world_matrix(by_name("Cube").id).unwrap();
        assert!(back.abs_diff_eq(world, 1e-5), "{format:?}: the cube moved: {back} against {world}");
        assert_eq!(opened.meshes[&by_name("Cube").id].triangle_count(), triangles, "{format:?}");

        // Saved again without its pivot, the cube is still there and the pivot is gone.
        let pivot = by_name("Pivot").id;
        opened.execute("object.delete", &json!({"id": pivot.get()})).unwrap();
        let (again, _) = opened.save_usd(format).unwrap();
        let mut reopened = Session::new();
        reopened.open_usd(&again).unwrap();
        let names: Vec<_> = reopened.scene.objects().iter().map(|o| o.name.clone()).collect();
        assert_eq!(names, ["Cube"], "{format:?}");
    }
}

#[test]
fn a_file_that_is_not_usd_leaves_the_document_as_it_was() {
    let mut s = Session::new();
    s.add_empty(Some("Kept"));
    assert!(s.open_usd(b"not a scene").is_err());
    assert_eq!(s.scene.objects().len(), 1);
}
