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

mod history {
    use serde_json::{Value, json};

    use crate::Session;
    use l3d_core::{Id, Vec3};

    fn run(s: &mut Session, command: &str, params: Value) -> Result<Value, String> {
        s.call("engine.execute", &json!({"command": command, "params": params}))
    }

    fn add(s: &mut Session, name: &str) -> u64 {
        run(s, "object.addEmpty", json!({"name": name})).unwrap()["id"].as_u64().unwrap()
    }

    fn world(s: &Session, id: u64) -> Vec3 {
        s.scene().world_matrix(Id::from_raw(id)).unwrap().transform_point3(Vec3::ZERO)
    }

    fn undo_count(s: &mut Session) -> usize {
        s.call("session.history", &json!({})).unwrap()["undo"].as_array().unwrap().len()
    }

    #[test]
    fn undo_takes_a_change_back_and_redo_makes_it_again() {
        let mut s = Session::new();
        let a = add(&mut s, "A");
        run(&mut s, "object.move", json!({"by": [2, 0, 0]})).unwrap();
        let moved = world(&s, a);
        assert_eq!(run(&mut s, "edit.undo", json!({})).unwrap()["undid"], "Move");
        assert!(world(&s, a).x < moved.x, "undo should put the object back");
        run(&mut s, "edit.redo", json!({})).unwrap();
        assert!((world(&s, a) - moved).length() < 1e-5, "redo should move it again");
        run(&mut s, "edit.undo", json!({})).unwrap();
        run(&mut s, "edit.undo", json!({})).unwrap();
        assert!(s.scene().objects().is_empty(), "undoing the add removes the object");
        assert!(run(&mut s, "edit.undo", json!({})).is_err(), "there is nothing left to undo");
    }

    #[test]
    fn a_new_change_ends_what_redo_could_make_again() {
        let mut s = Session::new();
        add(&mut s, "A");
        run(&mut s, "object.move", json!({"by": [1, 0, 0]})).unwrap();
        run(&mut s, "edit.undo", json!({})).unwrap();
        run(&mut s, "object.move", json!({"by": [0, 1, 0]})).unwrap();
        assert!(run(&mut s, "edit.redo", json!({})).is_err());
    }

    #[test]
    fn a_command_that_fails_part_way_changes_nothing_and_leaves_no_step() {
        let mut s = Session::new();
        let a = add(&mut s, "A");
        let b = add(&mut s, "B");
        let steps = undo_count(&mut s);
        assert!(run(&mut s, "object.delete", json!({"ids": [b, 999]})).is_err());
        assert_eq!(s.scene().objects().len(), 2, "a refused delete keeps every object");
        assert_eq!(undo_count(&mut s), steps, "a refused command makes no undo step");
        assert!(run(&mut s, "object.scale", json!({"ids": [a], "by": 0})).is_err());
        assert!(run(&mut s, "object.move", json!({"ids": [a]})).is_err());
        assert!(run(&mut s, "object.rename", json!({"id": a, "name": "  "})).is_err());
        assert_eq!(undo_count(&mut s), steps);
    }

    #[test]
    fn an_id_is_never_handed_out_again_after_an_undo() {
        let mut s = Session::new();
        let first = add(&mut s, "A");
        run(&mut s, "edit.undo", json!({})).unwrap();
        let second = add(&mut s, "B");
        assert_ne!(first, second, "an undone object's id still names it in the journal and in files");
    }

    #[test]
    fn a_move_goes_along_the_world_axes_under_a_turned_and_scaled_parent() {
        let mut s = Session::new();
        let parent = add(&mut s, "Parent");
        run(&mut s, "object.setTransform", json!({"id": parent, "rotation": [0, 90, 0], "scale": [2, 2, 2]})).unwrap();
        let child = add(&mut s, "Child");
        run(&mut s, "object.parent", json!({"id": child, "parent": parent})).unwrap();
        let before = world(&s, child);
        run(&mut s, "object.move", json!({"ids": [child], "by": [1, 0, 0]})).unwrap();
        let step = world(&s, child) - before;
        assert!((step - Vec3::X).length() < 1e-4, "the child should move one metre along world X, moved {step}");
    }

    #[test]
    fn moving_a_parent_and_its_child_together_moves_the_child_once() {
        let mut s = Session::new();
        let parent = add(&mut s, "Parent");
        let child = add(&mut s, "Child");
        run(&mut s, "object.parent", json!({"id": child, "parent": parent})).unwrap();
        run(&mut s, "object.move", json!({"ids": [parent, child], "by": [1, 0, 0]})).unwrap();
        assert!((world(&s, child) - world(&s, parent)).length() < 1e-5, "the child should stay with its parent");
    }

    #[test]
    fn parenting_keeps_the_object_where_it_is_unless_asked_not_to() {
        let mut s = Session::new();
        let parent = add(&mut s, "Parent");
        run(&mut s, "object.setTransform", json!({"id": parent, "translation": [3, 1, 0], "rotation": [0, 45, 0]})).unwrap();
        let kept = add(&mut s, "Kept");
        run(&mut s, "object.setTransform", json!({"id": kept, "translation": [0, 0, 2]})).unwrap();
        let loose = add(&mut s, "Loose");
        run(&mut s, "object.setTransform", json!({"id": loose, "translation": [0, 0, 2]})).unwrap();
        let before = world(&s, kept);
        run(&mut s, "object.parent", json!({"id": kept, "parent": parent})).unwrap();
        run(&mut s, "object.parent", json!({"id": loose, "parent": parent, "keep": false})).unwrap();
        assert!((world(&s, kept) - before).length() < 1e-4, "kept should stay put");
        assert!((world(&s, loose) - before).length() > 0.5, "loose should move with its new parent");
        run(&mut s, "object.parent", json!({"id": kept, "parent": null})).unwrap();
        assert!((world(&s, kept) - before).length() < 1e-4, "unparenting keeps it put too");
    }

    #[test]
    fn a_rotation_turns_an_object_about_its_own_origin() {
        let mut s = Session::new();
        let a = add(&mut s, "A");
        run(&mut s, "object.setTransform", json!({"id": a, "translation": [3, 0, 0]})).unwrap();
        let m0 = s.scene().world_matrix(Id::from_raw(a)).unwrap();
        run(&mut s, "object.rotate", json!({"by": [0, 90, 0]})).unwrap();
        let m1 = s.scene().world_matrix(Id::from_raw(a)).unwrap();
        assert!((world(&s, a) - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-4, "its origin stays where it was");
        assert!((m1.transform_vector3(Vec3::X) - m0.transform_vector3(Vec3::X)).length() > 1.0, "its axes turn");
    }

    #[test]
    fn the_selection_follows_adds_deletes_and_select_commands() {
        let mut s = Session::new();
        let a = add(&mut s, "A");
        let b = add(&mut s, "B");
        let selection = |s: &mut Session| s.call("session.selection", &json!({})).unwrap();
        assert_eq!(selection(&mut s)["selected"], json!([b]), "a new object is selected on its own");
        run(&mut s, "object.select", json!({"ids": [a], "extend": true})).unwrap();
        assert_eq!(selection(&mut s)["active"], json!(a), "the object selected last is active");
        run(&mut s, "object.selectAll", json!({})).unwrap();
        assert_eq!(selection(&mut s)["active"], json!(a), "select all keeps the active object");
        run(&mut s, "object.delete", json!({"id": a})).unwrap();
        assert_eq!(selection(&mut s)["selected"], json!([b]), "a deleted object leaves the selection");
        run(&mut s, "object.selectNone", json!({})).unwrap();
        assert!(run(&mut s, "object.move", json!({"by": [1, 0, 0]})).is_err(), "nothing is selected to move");
        run(&mut s, "edit.undo", json!({})).unwrap();
        assert_eq!(selection(&mut s)["selected"].as_array().map(Vec::len), Some(2), "undo brings the selection back with the object");
    }
}

mod views {
    use serde_json::{Value, json};

    use l3d_core::Vec2;
    use l3d_render::{Gizmo, Handle, Screen, Tool};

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

    fn selected(s: &mut Session) -> Vec<u64> {
        let out = s.call("session.selection", &json!({})).unwrap();
        out["selected"].as_array().unwrap().iter().filter_map(Value::as_u64).collect()
    }

    fn click(view: u64, device: Device, x: f32, y: f32, flags: u16) {
        let mut down = at(device, Phase::Down, x, y, input::PRIMARY, 0);
        let mut up = at(device, Phase::Up, x + 1.0, y, 0, 80);
        (down.flags, up.flags) = (flags, flags);
        send(view, &[down, up]);
    }

    #[test]
    fn clicking_an_object_selects_it_and_dragging_across_it_does_not() {
        let mut s = Session::new();
        let sphere = s.execute("object.addSphere", &json!({"detail": 2})).unwrap()["id"].as_u64().unwrap();
        let view = attach(&mut s);
        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("object.selectNone", &json!({})).unwrap();

        click(view, Device::Mouse, 100.0, 50.0, 0);
        assert_eq!(selected(&mut s), vec![sphere], "a click on the sphere selects it");
        click(view, Device::Mouse, 2.0, 2.0, 0);
        assert!(selected(&mut s).is_empty(), "a click on empty space selects nothing");

        let before = camera(&mut s, view);
        send(
            view,
            &[
                at(Device::Mouse, Phase::Down, 100.0, 50.0, input::PRIMARY, 0),
                at(Device::Mouse, Phase::Move, 160.0, 50.0, input::PRIMARY, 16),
                at(Device::Mouse, Phase::Up, 160.0, 50.0, 0, 32),
            ],
        );
        assert!(selected(&mut s).is_empty(), "a drag turns the view and selects nothing");
        assert_ne!(camera(&mut s, view)["yaw"], before["yaw"]);

        s.execute("view.frameAll", &json!({})).unwrap();
        click(view, Device::Touch, 100.0, 50.0, 0);
        assert_eq!(selected(&mut s), vec![sphere], "a tap selects too");
        click(view, Device::Mouse, 100.0, 50.0, input::SHIFT);
        assert!(selected(&mut s).is_empty(), "Shift-clicking the active object takes it out");
    }

    /// A point on `handle` of the handles the active view would show for `tool`, a way along it, and the way it runs.
    fn handle_point(s: &mut Session, tool: Tool, handle: Handle, width: u32, height: u32) -> (Vec2, Vec2) {
        let active = s.render_scene().active.expect("something is selected");
        let gizmo = Gizmo::new(tool, active).expect("the tool has handles");
        let camera = s.active_view().unwrap().with(|v| v.camera);
        let shapes = gizmo.shapes(&Screen { camera: &camera, width, height, scale: 1.0 });
        let points = &shapes.iter().find(|(h, _)| *h == handle).expect("the handle is drawn").1;
        // An arrow runs from its first point to its last; a ring's first eighth is near enough straight.
        let (a, b) = (points[0], if points.len() > 2 { points[points.len() / 8] } else { points[points.len() - 1] });
        (a.lerp(b, 0.75), (b - a).normalize())
    }

    fn transform(s: &mut Session, id: u64, part: &str) -> Vec<f64> {
        let objects = s.call("scene.objects", &json!({})).unwrap();
        let object = objects.as_array().unwrap().iter().find(|o| o["id"] == id).unwrap().clone();
        object["transform"][part].as_array().unwrap().iter().filter_map(Value::as_f64).collect()
    }

    fn edit(s: &mut Session) -> Value {
        s.call("session.edit", &json!({})).unwrap()
    }

    fn undo_labels(s: &mut Session) -> Vec<String> {
        let out = s.call("session.history", &json!({})).unwrap();
        out["undo"].as_array().unwrap().iter().filter_map(|l| l.as_str().map(str::to_owned)).collect()
    }

    #[test]
    fn dragging_a_handle_changes_the_selection_in_one_undo_step_and_missing_it_moves_the_view() {
        let mut s = Session::new();
        let sphere = s.execute("object.addSphere", &json!({"detail": 2})).unwrap()["id"].as_u64().unwrap();
        let view = s.call("viewport.attach", &json!({"width": 400, "height": 300, "scale": 1.0})).unwrap()["viewport"].as_u64().unwrap();
        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("object.select", &json!({"ids": [sphere]})).unwrap();
        assert_eq!(s.execute("view.tool", &json!({"tool": "move"})).unwrap()["tool"], "move");
        let before_camera = camera(&mut s, view);
        let steps = undo_labels(&mut s).len();

        let (p, out) = handle_point(&mut s, Tool::Move, Handle::Axis(0), 400, 300);
        let (q, r) = (p + out * 20.0, p + out * 40.0);
        send(
            view,
            &[
                at(Device::Mouse, Phase::Down, p.x, p.y, input::PRIMARY, 0),
                at(Device::Mouse, Phase::Move, q.x, q.y, input::PRIMARY, 16),
                at(Device::Mouse, Phase::Move, r.x, r.y, input::PRIMARY, 32),
                at(Device::Mouse, Phase::Up, r.x, r.y, 0, 48),
            ],
        );
        let moved = transform(&mut s, sphere, "translation");
        assert!(moved[0] > 0.0 && moved[1].abs() < 1e-5 && moved[2].abs() < 1e-5, "dragging the X arrow out moves along +X, got {moved:?}");
        let labels = undo_labels(&mut s);
        assert_eq!((labels.len(), labels.last().map(String::as_str)), (steps + 1, Some("Move")), "the whole drag is one step");
        assert_eq!(camera(&mut s, view)["yaw"], before_camera["yaw"], "a handle drag leaves the camera alone");
        assert_eq!(selected(&mut s), vec![sphere], "and the selection as it was");

        send(
            view,
            &[
                at(Device::Mouse, Phase::Down, 5.0, 5.0, input::PRIMARY, 100),
                at(Device::Mouse, Phase::Move, 60.0, 5.0, input::PRIMARY, 116),
                at(Device::Mouse, Phase::Up, 60.0, 5.0, 0, 132),
            ],
        );
        assert_ne!(camera(&mut s, view)["yaw"], before_camera["yaw"], "a drag off the handles turns the view");
        assert_eq!(transform(&mut s, sphere, "translation"), moved, "and moves nothing");

        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("view.tool", &json!({"tool": "rotate"})).unwrap();
        let (p, along) = handle_point(&mut s, Tool::Rotate, Handle::Axis(1), 400, 300);
        let q = p + along * 30.0;
        send(
            view,
            &[
                at(Device::Touch, Phase::Down, p.x, p.y, 0, 200),
                at(Device::Touch, Phase::Move, q.x, q.y, 0, 216),
                at(Device::Touch, Phase::Up, q.x, q.y, 0, 232),
            ],
        );
        let turned = transform(&mut s, sphere, "rotation");
        assert!(turned[1].abs() > 1.0, "a finger dragged along the Y ring turns about Y, got {turned:?}");
        assert_eq!(undo_labels(&mut s).last().map(String::as_str), Some("Rotate"));
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(transform(&mut s, sphere, "rotation").iter().all(|a| a.abs() < 1e-4), "one undo takes the whole turn back");
    }

    #[test]
    fn picking_by_number_selects_what_a_click_there_would() {
        let mut s = Session::new();
        let sphere = s.execute("object.addSphere", &json!({"detail": 2})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.selectNone", &json!({})).unwrap();
        let _view = attach(&mut s);
        s.execute("view.frameAll", &json!({})).unwrap();
        let out = s.execute("view.pick", &json!({"x": 100.0, "y": 50.0})).unwrap();
        assert_eq!(out["picked"], sphere);
        assert_eq!(selected(&mut s), vec![sphere]);
        let out = s.execute("view.pick", &json!({"x": 1.0, "y": 99.0, "extend": true})).unwrap();
        assert!(out["picked"].is_null());
        assert_eq!(selected(&mut s), vec![sphere], "an extending click on empty space keeps the selection");
    }

    #[test]
    fn a_click_in_edit_mode_picks_an_element_of_the_edited_mesh() {
        let mut s = Session::new();
        let cube = s.execute("object.addCube", &json!({})).unwrap()["id"].as_u64().unwrap();
        let _view = attach(&mut s);
        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("mode.edit", &json!({})).unwrap();
        s.execute("mesh.selectFaces", &json!({})).unwrap();
        let out = s.execute("view.pick", &json!({"x": 100.0, "y": 50.0})).unwrap();
        assert!(out["picked"].is_u64(), "a face of the cube is under the middle of the view: {out}");
        assert_eq!(out["selected"], json!([out["picked"]]));
        assert_eq!(selected(&mut s), vec![cube], "the object selection stays as it was");
        let out = s.execute("view.pick", &json!({"x": 1.0, "y": 99.0})).unwrap();
        assert!(out["picked"].is_null());
        assert_eq!(out["selected"], json!([]), "a click on empty space selects no element");
    }

    #[test]
    fn in_edit_mode_the_handles_move_the_selected_face_in_one_undo_step() {
        let mut s = Session::new();
        s.execute("object.addCube", &json!({})).unwrap();
        let view = s.call("viewport.attach", &json!({"width": 400, "height": 300, "scale": 1.0})).unwrap()["viewport"].as_u64().unwrap();
        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("mode.edit", &json!({})).unwrap();
        s.execute("view.tool", &json!({"tool": "move"})).unwrap();
        assert!(s.render_scene().active.is_none(), "with nothing selected there are no handles");
        s.execute("mesh.selectFaces", &json!({})).unwrap();
        let faces = s.call("mesh.elements", &json!({})).unwrap();
        let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).unwrap()["id"].clone();
        s.execute("mesh.select", &json!({"ids": [top]})).unwrap();
        let steps = undo_labels(&mut s).len();

        let (p, out) = handle_point(&mut s, Tool::Move, Handle::Axis(1), 400, 300);
        let (q, r) = (p + out * 20.0, p + out * 40.0);
        send(
            view,
            &[
                at(Device::Mouse, Phase::Down, p.x, p.y, input::PRIMARY, 0),
                at(Device::Mouse, Phase::Move, q.x, q.y, input::PRIMARY, 16),
                at(Device::Mouse, Phase::Move, r.x, r.y, input::PRIMARY, 32),
                at(Device::Mouse, Phase::Up, r.x, r.y, 0, 48),
            ],
        );
        let heights = |s: &mut Session| -> Vec<f64> {
            s.execute("mesh.selectVertices", &json!({})).unwrap();
            let verts = s.call("mesh.elements", &json!({})).unwrap();
            s.execute("mesh.selectFaces", &json!({})).unwrap();
            verts["elements"].as_array().unwrap().iter().filter_map(|v| v["position"][1].as_f64()).collect()
        };
        let raised = heights(&mut s);
        assert_eq!(raised.iter().filter(|y| **y > 1.0).count(), 4, "dragging the Y arrow up raises the top face, got {raised:?}");
        assert_eq!(raised.iter().filter(|y| **y < -0.99).count(), 4, "and leaves the bottom where it was");
        let labels = undo_labels(&mut s);
        assert_eq!((labels.len(), labels.last().map(String::as_str)), (steps + 1, Some("Move")), "the whole drag is one step");
        assert_eq!(edit(&mut s)["selected"], json!([top]), "the face stays selected");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(heights(&mut s).iter().all(|y| y.abs() <= 1.0 + 1e-5), "undo puts the face back");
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

    #[test]
    fn with_the_knife_a_pen_stroke_in_edit_mode_cuts_the_mesh_in_one_undo_step() {
        let mut s = Session::new();
        s.execute("object.addCube", &json!({})).unwrap();
        let view = attach(&mut s);
        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("view.tool", &json!({"tool": "knife"})).unwrap();
        let stroke = [
            at(Device::Pen, Phase::Down, 100.0, 2.0, 0, 0),
            at(Device::Pen, Phase::Move, 100.0, 50.0, 0, 16),
            at(Device::Pen, Phase::Up, 100.0, 98.0, 0, 32),
        ];
        let before = camera(&mut s, view);
        send(view, &stroke);
        assert_ne!(camera(&mut s, view), before, "outside Edit mode the knife draws nothing and the pen turns the view");

        s.execute("view.frameAll", &json!({})).unwrap();
        s.execute("mode.edit", &json!({})).unwrap();
        s.execute("mesh.selectEdges", &json!({})).unwrap();
        let faces = edit(&mut s)["faces"].clone();
        let steps = undo_labels(&mut s).len();
        let before = camera(&mut s, view);
        send(view, &stroke);
        let after = edit(&mut s);
        assert!(after["faces"].as_u64() > faces.as_u64(), "the stroke split the faces it crossed: {after}");
        assert_eq!(camera(&mut s, view), before, "drawing the line leaves the view where it was");
        let labels = undo_labels(&mut s);
        assert_eq!((labels.len(), labels.last().map(String::as_str)), (steps + 1, Some("Knife")));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(edit(&mut s)["faces"], faces);

        let tap = [at(Device::Pen, Phase::Down, 100.0, 50.0, 0, 0), at(Device::Pen, Phase::Up, 101.0, 50.0, 0, 16)];
        send(view, &tap);
        assert_eq!(edit(&mut s)["faces"], faces, "a tap draws no line");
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

#[test]
fn a_saved_project_reopens_as_it_was_and_keeps_handing_out_new_ids() {
    let mut s = Session::new();
    let pivot = s.add_empty(Some("Pivot"));
    let cube = s.add_mesh("Cube".into(), l3d_modifiers::smooth_cube(2.0, 1).unwrap());
    let gone = s.add_empty(Some("Gone"));
    s.scene.set_parent(cube, Some(pivot)).unwrap();
    s.execute("object.move", &json!({"ids": [pivot.get()], "by": [1.0, 2.0, 3.0]})).unwrap();
    s.execute("object.delete", &json!({"id": gone.get()})).unwrap();
    let world = s.scene.world_matrix(cube).unwrap();

    let bytes = s.save_project().unwrap();
    let mut opened = Session::new();
    opened.execute("object.addEmpty", &json!({})).unwrap();
    assert!(opened.open_project(&bytes).unwrap().is_empty());
    assert_eq!(opened.scene.objects().len(), 2, "the project replaces the document");
    assert_eq!(opened.scene.get(cube).and_then(|o| o.parent), Some(pivot), "ids and parents are kept");
    assert!(opened.scene.world_matrix(cube).unwrap().abs_diff_eq(world, 1e-5));
    assert_eq!(opened.meshes[&cube], s.meshes[&cube]);
    assert!(opened.undo().is_err(), "a reopened project starts with no undo steps");
    let added = opened.add_empty(None);
    assert!(added.get() > gone.get(), "the id of a deleted object isn't handed out again");

    assert!(opened.open_project(b"not a project").is_err());
    assert_eq!(opened.scene.objects().len(), 3, "a file that isn't a project leaves the document as it was");
}

#[test]
fn a_session_without_automation_folders_opens_and_saves_no_file_by_name() {
    let mut s = Session::new();
    s.add_empty(Some("Kept"));
    let path = std::env::temp_dir().join("l3d-engine-no-roots.loki3d");
    assert!(s.execute("file.save", &json!({"path": path.to_str().unwrap()})).is_err());
    assert!(!path.exists());
    assert!(s.execute("file.open", &json!({"path": path.to_str().unwrap()})).is_err());
    assert_eq!(s.scene.objects().len(), 1);
}

#[test]
fn a_shape_is_added_as_polygons_and_keeps_them_through_undo_and_a_project() {
    let mut s = Session::new();
    let run = |s: &mut Session, command: &str, params: serde_json::Value| s.call("engine.execute", &json!({"command": command, "params": params}));
    let cube = run(&mut s, "object.addCube", json!({})).unwrap();
    assert_eq!(cube["faces"], 6);
    assert!(cube["triangles"].as_u64().unwrap() > 6, "the squares are drawn as triangles");
    run(&mut s, "object.addTorus", json!({"segments": 8, "rings": 6, "name": "Ring"})).unwrap();
    let listed = s.call("scene.objects", &json!({})).unwrap();
    assert_eq!(listed[1]["name"], "Ring");
    assert_eq!(listed[1]["faces"], 48);

    let bytes = s.save_project().unwrap();
    let mut opened = Session::new();
    opened.open_project(&bytes).unwrap();
    let faces =
        |s: &mut Session| s.call("scene.objects", &json!({})).unwrap().as_array().unwrap().iter().map(|o| o["faces"].clone()).collect::<Vec<_>>();
    assert_eq!(faces(&mut opened), vec![json!(6), json!(48)], "the quads came back as triangles");

    s.call("engine.execute", &json!({"command": "edit.undo"})).unwrap();
    assert_eq!(faces(&mut s), vec![json!(6)]);
    s.call("engine.execute", &json!({"command": "edit.redo"})).unwrap();
    assert_eq!(faces(&mut s), vec![json!(6), json!(48)]);
}

#[test]
fn a_shape_out_of_range_adds_nothing() {
    let mut s = Session::new();
    for (command, params) in [
        ("object.addCircle", json!({"segments": 2})),
        ("object.addUvSphere", json!({"radius": -1})),
        ("object.addTorus", json!({"ring": 1, "tube": 2})),
        ("object.addGrid", json!({"x_cuts": "ten"})),
    ] {
        let err = s.call("engine.execute", &json!({"command": command, "params": params})).unwrap_err();
        assert!(!err.is_empty());
    }
    assert_eq!(s.call("scene.objects", &json!({})).unwrap(), json!([]));
    assert!(s.call("session.history", &json!({})).unwrap()["undo"].as_array().unwrap().is_empty());
}

fn edit(s: &mut Session) -> Value {
    s.call("session.edit", &json!({})).unwrap()
}

#[test]
fn edit_mode_selects_elements_and_keeps_the_same_part_selected_across_kinds() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    let out = s.execute("mode.edit", &json!({})).unwrap();
    assert_eq!((out["kind"].as_str(), out["vertices"].as_u64(), out["faces"].as_u64()), (Some("vertex"), Some(8), Some(6)));
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let faces = s.call("mesh.elements", &json!({})).unwrap();
    let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).expect("the top face")["id"].clone();
    let out = s.execute("mesh.select", &json!({"ids": [top]})).unwrap();
    assert_eq!(out["selected"], json!([top]));
    // The same part of the mesh stays selected as the kind changes: the top face's four corners, then its four sides.
    let out = s.execute("mesh.selectVertices", &json!({})).unwrap();
    assert_eq!(out["selected"].as_array().map(Vec::len), Some(4));
    let corners = s.call("mesh.elements", &json!({})).unwrap();
    assert!(corners["elements"].as_array().unwrap().iter().all(|v| v["selected"] == json!(v["position"][1].as_f64() > Some(0.0))));
    let out = s.execute("mesh.selectEdges", &json!({})).unwrap();
    assert_eq!(out["selected"].as_array().map(Vec::len), Some(4));
    let out = s.execute("mesh.selectFaces", &json!({})).unwrap();
    assert_eq!(out["selected"], json!([top]));
    let out = s.execute("object.selectAll", &json!({})).unwrap();
    assert_eq!(out["selected"].as_array().map(Vec::len), Some(6), "select all takes every face");
    s.execute("object.selectNone", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["selected"], json!([]));
    assert!(s.execute("mesh.select", &json!({"ids": [12345]})).is_err(), "an id the mesh doesn't have is refused");
    let history = s.call("session.history", &json!({})).unwrap();
    assert_eq!(history["undo"].as_array().map(Vec::len), Some(1), "selecting makes no undo step, only adding the cube did");
    s.execute("mode.object", &json!({})).unwrap();
    assert!(edit(&mut s)["object"].is_null());
    assert!(s.execute("mesh.selectFaces", &json!({})).is_err(), "selecting elements needs Edit mode");
}

#[test]
fn edit_mode_needs_a_mesh_and_ends_when_its_object_is_no_longer_active() {
    let mut s = Session::new();
    assert!(s.execute("mode.edit", &json!({})).is_err(), "nothing is selected");
    s.execute("object.addEmpty", &json!({})).unwrap();
    assert!(s.execute("mode.edit", &json!({})).is_err(), "an empty has no mesh");
    // A mesh that is only triangles opens too, with as many faces as it has triangles.
    let sphere = s.execute("object.addSphere", &json!({"detail": 1})).unwrap();
    let out = s.execute("mode.edit", &json!({})).unwrap();
    assert_eq!(out["faces"], sphere["triangles"]);
    assert!(s.execute("object.delete", &json!({})).is_err(), "Delete doesn't take the object away while its mesh is edited");
    assert!(s.execute("object.select", &json!({"ids": [1]})).is_err());
    s.execute("object.addPlane", &json!({})).unwrap();
    assert_eq!(s.mode(), Mode::Object, "adding an object makes it the active one, which ends Edit mode");
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mode(), Mode::Object, "undoing the plane's adding takes away the object being edited");
    assert!(edit(&mut s)["object"].is_null());
}

fn corners(s: &mut Session) -> Vec<Vec3> {
    let kind = edit(s)["kind"].as_str().unwrap().to_owned();
    s.execute("mesh.selectVertices", &json!({})).unwrap();
    let verts = s.call("mesh.elements", &json!({})).unwrap();
    s.execute(
        &format!(
            "mesh.select{}",
            match kind.as_str() {
                "edge" => "Edges",
                "face" => "Faces",
                _ => "Vertices",
            }
        ),
        &json!({}),
    )
    .unwrap();
    let at = |v: &Value| Vec3::new(v[0].as_f64().unwrap() as f32, v[1].as_f64().unwrap() as f32, v[2].as_f64().unwrap() as f32);
    verts["elements"].as_array().unwrap().iter().filter(|v| v["selected"] == true).map(|v| at(&v["position"])).collect()
}

#[test]
fn selected_elements_move_turn_and_scale_in_the_world_around_their_middle() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    // The object is twice the size and turned a quarter about Y, so a move in the world is half as far in its own space.
    s.execute("object.scale", &json!({"by": 2})).unwrap();
    s.execute("object.rotate", &json!({"by": [0, 90, 0]})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.move", &json!({"by": [0, 1, 0]})).is_err(), "nothing is selected to move");
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let faces = s.call("mesh.elements", &json!({})).unwrap();
    let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).unwrap()["id"].clone();
    s.execute("mesh.select", &json!({"ids": [top]})).unwrap();

    s.execute("mesh.move", &json!({"by": [0, 1, 0]})).unwrap();
    assert!(corners(&mut s).iter().all(|c| (c.y - 1.5).abs() < 1e-4), "a metre up in the world is half a unit in the object");
    s.execute("mesh.scale", &json!({"by": 2})).unwrap();
    let wide = corners(&mut s);
    assert!(wide.iter().all(|c| (c.x.abs() - 2.0).abs() < 1e-4 && (c.z.abs() - 2.0).abs() < 1e-4), "the face doubles around its middle: {wide:?}");
    assert!(wide.iter().all(|c| (c.y - 1.5).abs() < 1e-4), "and stays at its height");
    s.execute("mesh.rotate", &json!({"by": [0, 45, 0]})).unwrap();
    let turned = corners(&mut s);
    assert!(turned.iter().any(|c| c.x.abs() < 1e-3), "turned an eighth about its middle, a corner lies on an axis: {turned:?}");
    assert!(s.execute("mesh.scale", &json!({"by": 0})).is_err());

    let history = s.call("session.history", &json!({})).unwrap();
    let labels: Vec<&str> = history["undo"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(labels[labels.len() - 3..], ["Move", "Scale", "Rotate"]);
    for _ in 0..3 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert!(corners(&mut s).iter().all(|c| (c.y - 1.0).abs() < 1e-4 && (c.x.abs() - 1.0).abs() < 1e-4), "undo takes each change back");
    assert_eq!(s.mode(), Mode::Edit, "and Edit mode goes on");
}

#[test]
fn a_mesh_of_triangles_keeps_its_polygons_once_changed_and_undo_takes_it_back() {
    let mut s = Session::new();
    s.execute("object.addSphere", &json!({"detail": 1})).unwrap();
    let faces = |s: &mut Session| s.call("scene.objects", &json!({})).unwrap()[0]["faces"].clone();
    assert!(faces(&mut s).is_null(), "a sphere of triangles has no polygons of its own");
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("object.selectAll", &json!({})).unwrap();
    s.execute("mesh.move", &json!({"by": [1, 0, 0]})).unwrap();
    assert!(faces(&mut s).is_u64(), "once changed in Edit mode, the mesh keeps its polygons");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(faces(&mut s).is_null());
    assert!(corners(&mut s).iter().all(|c| c.length() < 1.0 + 1e-3), "and Edit mode shows the mesh as it was again");
}

#[test]
fn extruding_a_face_pulls_out_a_new_one_that_stays_selected_and_undoes_in_one_step() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("object.scale", &json!({"by": 2})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.extrude", &json!({})).is_err(), "nothing is selected");
    s.execute("mesh.selectVertices", &json!({})).unwrap();
    let verts = s.call("mesh.elements", &json!({})).unwrap();
    let one = verts["elements"][0]["id"].clone();
    s.execute("mesh.select", &json!({"ids": [one]})).unwrap();
    assert!(s.execute("mesh.extrude", &json!({})).is_err(), "a vertex alone covers no face");

    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let faces = s.call("mesh.elements", &json!({})).unwrap();
    let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).unwrap()["id"].clone();
    s.execute("mesh.select", &json!({"ids": [top]})).unwrap();
    let before = edit(&mut s);
    s.execute("mesh.extrude", &json!({"distance": 1})).unwrap();
    let after = edit(&mut s);
    assert!(after["faces"].as_u64() > before["faces"].as_u64(), "the sides are new faces");
    assert_eq!(after["selected"].as_array().map(Vec::len), Some(1));
    assert_ne!(after["selected"][0], top, "the new face is selected in place of the old");
    assert!(corners(&mut s).iter().all(|c| (c.y - 1.5).abs() < 1e-4), "a metre out in the world is half a unit in the doubled object");

    // Without a distance, the face comes out as far as its edges are long, here the cube's side.
    s.execute("mesh.extrude", &json!({})).unwrap();
    assert!(corners(&mut s).iter().all(|c| (c.y - 3.5).abs() < 1e-4));

    let history = s.call("session.history", &json!({})).unwrap();
    let labels: Vec<&str> = history["undo"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(labels[labels.len() - 2..], ["Extrude", "Extrude"]);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], before["faces"], "undo takes both extrusions back");
    assert_eq!(s.mode(), Mode::Edit);
}

#[test]
fn extruding_with_vertices_picked_selects_the_new_vertices() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let faces = s.call("mesh.elements", &json!({})).unwrap();
    let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).unwrap()["id"].clone();
    s.execute("mesh.select", &json!({"ids": [top]})).unwrap();
    s.execute("mesh.selectVertices", &json!({})).unwrap();
    s.execute("mesh.extrude", &json!({"distance": 0.5})).unwrap();
    let picked = corners(&mut s);
    assert_eq!(picked.len(), 4, "the four corners of the new face");
    assert!(picked.iter().all(|c| c.y > 1.4), "and they are the moved ones");
}

#[test]
fn an_inset_face_is_selected_inside_its_rim_and_can_be_pulled_out_next() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("object.scale", &json!({"by": 2})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.inset", &json!({})).is_err(), "nothing is selected");
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let faces = s.call("mesh.elements", &json!({})).unwrap();
    let top = faces["elements"].as_array().unwrap().iter().find(|f| f["position"][1].as_f64() > Some(0.5)).unwrap()["id"].clone();
    s.execute("mesh.select", &json!({"ids": [top]})).unwrap();
    let before = edit(&mut s);

    // Half a metre in the world is a quarter in the doubled object.
    s.execute("mesh.inset", &json!({"thickness": 0.5})).unwrap();
    assert!(edit(&mut s)["faces"].as_u64() > before["faces"].as_u64(), "the rim is new faces");
    let inner = corners(&mut s);
    assert!(inner.iter().all(|c| (c.x.abs() - 0.75).abs() < 1e-4 && (c.z.abs() - 0.75).abs() < 1e-4 && (c.y - 1.0).abs() < 1e-4), "{inner:?}");

    // Without a thickness, the rim is a quarter of the face's edges: 3 metres across, so 0.75 metres, 0.375 units.
    s.execute("mesh.inset", &json!({})).unwrap();
    assert!(corners(&mut s).iter().all(|c| (c.x.abs() - 0.375).abs() < 1e-4));
    s.execute("mesh.extrude", &json!({"distance": 1})).unwrap();
    assert!(corners(&mut s).iter().all(|c| (c.y - 1.5).abs() < 1e-4), "the inset face pulls out");

    let history = s.call("session.history", &json!({})).unwrap();
    let labels: Vec<&str> = history["undo"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(labels[labels.len() - 3..], ["Inset", "Inset", "Extrude"]);
    for _ in 0..3 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(edit(&mut s)["faces"], before["faces"]);
}

#[test]
fn a_loop_cut_from_one_selected_edge_selects_its_new_ring_and_undoes() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("mesh.selectEdges", &json!({})).unwrap();
    assert!(s.execute("mesh.loopCut", &json!({})).is_err(), "nothing is selected");
    let edges = s.call("mesh.elements", &json!({})).unwrap();
    let ids: Vec<Value> = edges["elements"].as_array().unwrap().iter().map(|e| e["id"].clone()).collect();
    s.execute("mesh.select", &json!({"ids": ids[..2]})).unwrap();
    assert!(s.execute("mesh.loopCut", &json!({})).is_err(), "two edges are selected");
    s.execute("mesh.select", &json!({"ids": [ids[0]]})).unwrap();
    let before = edit(&mut s);
    assert!(s.execute("mesh.loopCut", &json!({"cuts": 0})).is_err());
    assert_eq!(edit(&mut s)["faces"], before["faces"], "a refused cut changes nothing");

    s.execute("mesh.loopCut", &json!({"cuts": 2})).unwrap();
    let after = edit(&mut s);
    assert!(after["faces"].as_u64() > before["faces"].as_u64(), "the ring's faces became strips");
    assert_eq!(after["selected"].as_array().map(Vec::len), Some(8), "the two new rings round the cube are selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], before["faces"]);
}

#[test]
fn a_bevelled_edge_selects_its_new_face_and_a_width_too_wide_changes_nothing() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.bevel", &json!({})).is_err(), "nothing is selected");
    s.execute("mesh.selectEdges", &json!({})).unwrap();
    let edges = s.call("mesh.elements", &json!({})).unwrap();
    let first = edges["elements"][0]["id"].clone();
    s.execute("mesh.select", &json!({"ids": [first]})).unwrap();
    let before = edit(&mut s);
    assert!(s.execute("mesh.bevel", &json!({"width": 50})).is_err());
    assert_eq!(edit(&mut s)["faces"], before["faces"], "a refused bevel changes nothing");

    s.execute("mesh.bevel", &json!({})).unwrap();
    let after = edit(&mut s);
    assert!(after["faces"].as_u64() > before["faces"].as_u64(), "the edge became a face");
    assert!(after["selected"].as_array().is_some_and(|ids| ids.len() == 4), "the new face's four edges are selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], before["faces"]);
}

#[test]
fn a_knife_line_across_the_view_cuts_the_faces_it_crosses_in_one_undo_step() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.knife", &json!({"from": [100, 0], "to": [100, 100]})).is_err(), "no view is open");
    s.call("viewport.attach", &json!({"width": 200, "height": 100, "scale": 2.0})).unwrap();
    s.execute("view.frameAll", &json!({})).unwrap();
    s.execute("mesh.selectEdges", &json!({})).unwrap();
    let before = edit(&mut s);
    assert!(s.execute("mesh.knife", &json!({"from": [100, 50], "to": [100.5, 50]})).is_err(), "a line too short to cut along");
    assert!(s.execute("mesh.knife", &json!({"from": [2, 0], "to": [2, 100]})).is_err(), "a line beside the cube");
    assert!(s.execute("mesh.knife", &json!({"from": [100, 0]})).is_err());
    assert_eq!(edit(&mut s)["faces"], before["faces"], "a refused cut changes nothing");

    s.execute("mesh.knife", &json!({"from": [100, 0], "to": [100, 100]})).unwrap();
    let out = edit(&mut s);
    assert!(out["faces"].as_u64() > before["faces"].as_u64(), "the faces the line crosses are split: {out}");
    assert!(out["selected"].as_array().is_some_and(|ids| !ids.is_empty()), "the new edges are selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], before["faces"]);
}

#[test]
fn bridging_two_inset_faces_of_a_cube_makes_a_tunnel_in_one_undo_step() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    assert!(s.execute("mesh.bridge", &json!({})).is_err(), "nothing is selected");
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    // The face whose middle is at `z`, with x and y near nothing.
    let face_at = |s: &mut Session, z: f64| {
        let faces = s.call("mesh.elements", &json!({})).unwrap();
        faces["elements"]
            .as_array()
            .and_then(|all| {
                all.iter().find(|f| {
                    let p = |i: usize| f["position"][i].as_f64().unwrap_or(f64::NAN);
                    p(0).abs() < 1e-3 && p(1).abs() < 1e-3 && (p(2) - z).abs() < 1e-3
                })
            })
            .map(|f| f["id"].clone())
    };
    let mut inner = Vec::new();
    for z in [1.0, -1.0] {
        let face = face_at(&mut s, z).unwrap();
        s.execute("mesh.select", &json!({"ids": [face]})).unwrap();
        s.execute("mesh.inset", &json!({"thickness": 0.3})).unwrap();
        inner.push(face_at(&mut s, z).unwrap());
    }
    s.execute("mesh.select", &json!({"ids": [inner[0]]})).unwrap();
    let before = edit(&mut s);
    assert!(s.execute("mesh.bridge", &json!({})).is_err(), "one face has nothing to join to");
    assert_eq!(edit(&mut s)["faces"], before["faces"], "a refused bridge changes nothing");

    s.execute("mesh.select", &json!({"ids": inner})).unwrap();
    s.execute("mesh.bridge", &json!({})).unwrap();
    let after = edit(&mut s);
    assert_eq!(after["faces"].as_u64(), before["faces"].as_u64().map(|n| n - 2 + 4), "two faces became a four-walled tunnel");
    assert!(after["selected"].as_array().is_some_and(|ids| ids.len() == 4), "the tunnel's walls are selected");
    assert_eq!(after["vertices"], before["vertices"], "the tunnel reuses the faces' corners");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], before["faces"]);
}

#[test]
fn merging_the_top_of_a_cube_at_its_centre_makes_a_pyramid_in_one_undo_step() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("mesh.selectVertices", &json!({})).unwrap();
    assert!(s.execute("mesh.mergeAtCentre", &json!({})).is_err(), "nothing is selected");
    let verts = s.call("mesh.elements", &json!({})).unwrap();
    let top: Vec<Value> = verts["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["position"][1].as_f64().is_some_and(|y| y > 0.0))
        .map(|v| v["id"].clone())
        .collect();
    s.execute("mesh.select", &json!({"ids": [top[0]]})).unwrap();
    assert!(s.execute("mesh.mergeAtCentre", &json!({})).is_err(), "one vertex has nothing to merge with");
    let before = edit(&mut s);

    s.execute("mesh.select", &json!({"ids": top})).unwrap();
    s.execute("mesh.mergeAtCentre", &json!({})).unwrap();
    let after = edit(&mut s);
    assert_eq!(after["vertices"].as_u64(), before["vertices"].as_u64().map(|n| n - 3), "four corners became one");
    assert_eq!(after["faces"].as_u64(), before["faces"].as_u64().map(|n| n - 1), "the top face closed up");
    assert!(after["selected"].as_array().is_some_and(|ids| ids.len() == 1), "the merged vertex is selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["vertices"], before["vertices"]);
}

#[test]
fn merging_by_distance_measures_in_the_world_and_refuses_when_nothing_is_near() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    let before = edit(&mut s);
    assert!(s.execute("mesh.mergeByDistance", &json!({"distance": 0})).is_err(), "a distance of nothing");
    assert!(s.execute("mesh.mergeByDistance", &json!({"distance": 0.5})).is_err(), "the corners are further apart than that");
    assert_eq!(edit(&mut s)["vertices"], before["vertices"], "a refused merge changes nothing");

    s.execute("mode.object", &json!({})).unwrap();
    s.execute("object.scale", &json!({"by": 0.1})).unwrap();
    s.execute("mode.edit", &json!({})).unwrap();
    let result = s.execute("mesh.mergeByDistance", &json!({"distance": 0.5})).unwrap();
    assert!(result["removed"].as_u64().is_some_and(|n| n > 0), "shrunk in the world, the corners are near enough");
    assert!(edit(&mut s)["vertices"].as_u64() < before["vertices"].as_u64());
}

#[test]
fn a_mirror_modifier_changes_what_is_drawn_but_not_the_polygons_and_comes_back_with_the_project() {
    let mut s = Session::new();
    assert!(s.execute("modifier.add", &json!({"type": "mirror"})).is_err(), "nothing is selected");
    s.execute("object.addCube", &json!({})).unwrap();
    let cube = *s.selection.last().unwrap();
    let triangles = |s: &Session| s.meshes[&cube].triangle_count();
    let (drawn, faces) = (triangles(&s), s.polygons[&cube].face_count());
    assert!(s.execute("modifier.remove", &json!({"index": 0})).is_err(), "the cube has no modifiers yet");
    assert!(s.execute("modifier.add", &json!({"type": "a spell"})).is_err());

    // The cube sits across the X plane, so its mirrored copy lies over it: twice the triangles, the same polygons.
    let listed = s.execute("modifier.add", &json!({"type": "mirror"})).unwrap();
    assert_eq!(listed["modifiers"][0]["type"], "mirror");
    assert!(triangles(&s) > drawn, "the mirrored half is drawn");
    assert_eq!(s.polygons[&cube].face_count(), faces, "the polygons stay the cage the stack runs over");
    let objects = s.call("scene.objects", &json!({})).unwrap();
    assert_eq!(objects[0]["modifiers"][0]["type"], "mirror");

    // Settings change all or none; an unknown one leaves the modifier as it was.
    assert!(s.execute("modifier.set", &json!({"index": 0, "settings": {"axes": [false, false, false], "colour": 1}})).is_err());
    assert!(triangles(&s) > drawn);
    s.execute("modifier.set", &json!({"index": 0, "settings": {"enabled": false}})).unwrap();
    assert_eq!(triangles(&s), drawn, "a turned off modifier draws nothing of its own");
    assert!(s.execute("modifier.apply", &json!({})).is_err(), "a turned off modifier has nothing to apply");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(triangles(&s) > drawn, "undo turns it back on");

    // A second one below mirrors the result again, and moving it to the top changes nothing it draws.
    s.execute("modifier.add", &json!({"type": "mirror", "settings": {"axes": [false, true, false]}})).unwrap();
    let both = triangles(&s);
    assert!(both > drawn * 2, "the second mirror runs over the first one's result");
    s.execute("modifier.move", &json!({"index": 1, "to": 0})).unwrap();
    assert_eq!(s.call("modifier.list", &json!({})).unwrap()["modifiers"][0]["axes"], json!([false, true, false]));
    assert!(s.execute("modifier.apply", &json!({"index": 1})).is_err(), "only the top one applies");

    // The project keeps the stack; the reopened cube draws the same and its polygons are still the cage.
    let bytes = s.save_project().unwrap();
    let mut opened = Session::new();
    assert!(opened.open_project(&bytes).unwrap().is_empty());
    assert_eq!(opened.meshes[&cube].triangle_count(), both);
    assert_eq!(opened.polygons[&cube].face_count(), faces);
    assert_eq!(opened.call("modifier.list", &json!({"id": cube.get()})).unwrap()["modifiers"].as_array().map(Vec::len), Some(2));

    // Applying the top one bakes it into the polygons and leaves the other to run over them.
    s.execute("modifier.apply", &json!({})).unwrap();
    assert!(s.polygons[&cube].face_count() > faces, "the applied mirror's copy is now part of the polygons");
    assert_eq!(triangles(&s), both, "applying doesn't change the finished shape");
    assert_eq!(s.call("modifier.list", &json!({})).unwrap()["modifiers"].as_array().map(Vec::len), Some(1));
    s.execute("modifier.remove", &json!({"index": 0})).unwrap();
    assert!(!s.modifiers.contains_key(&cube), "an empty stack is dropped");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.polygons[&cube].face_count(), faces, "undo takes the apply back");
    assert_eq!(triangles(&s), both);
}

#[test]
fn an_edit_in_edit_mode_runs_the_stack_again() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    let cube = *s.selection.last().unwrap();
    s.execute("modifier.add", &json!({"type": "mirror"})).unwrap();
    let before = s.meshes[&cube].triangle_count();
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("mesh.selectFaces", &json!({})).unwrap();
    let face = s.call("mesh.elements", &json!({})).unwrap()["elements"][0]["id"].clone();
    s.execute("mesh.select", &json!({"ids": [face]})).unwrap();
    s.execute("mesh.extrude", &json!({"distance": 0.5})).unwrap();
    let cage = s.polygons[&cube].face_count();
    assert!(s.meshes[&cube].triangle_count() >= before + 2 * 2 * 4, "both the extrusion and its mirror are drawn");
    assert!(edit(&mut s)["faces"].as_u64() == u64::try_from(cage).ok(), "Edit mode shows the cage, not the mirror");
}

#[test]
fn an_array_repeats_a_cube_and_its_count_can_change_and_be_undone() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    let cube = *s.selection.last().unwrap();
    let one = s.meshes[&cube].triangle_count();
    s.execute("modifier.add", &json!({"type": "array", "settings": {"count": 3}})).unwrap();
    assert_eq!(s.meshes[&cube].triangle_count(), one * 3, "three cubes side by side");
    assert!(s.execute("modifier.set", &json!({"index": 0, "settings": {"count": 0}})).is_err());
    s.execute("modifier.set", &json!({"index": 0, "settings": {"count": 5}})).unwrap();
    assert_eq!(s.meshes[&cube].triangle_count(), one * 5);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.meshes[&cube].triangle_count(), one * 3);
    assert_eq!(s.call("modifier.list", &json!({})).unwrap()["modifiers"][0]["count"], 3);
}

#[test]
fn a_subdivision_modifier_smooths_a_cube_without_changing_the_cage_edit_mode_shows() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    let cube = *s.selection.last().unwrap();
    let rough = s.meshes[&cube].triangle_count();
    s.execute("modifier.add", &json!({"type": "subdivision"})).unwrap();
    let smooth = s.meshes[&cube].triangle_count();
    assert!(smooth > rough, "the view draws the smoothed shape");
    s.execute("modifier.set", &json!({"index": 0, "settings": {"level": 3}})).unwrap();
    assert!(s.meshes[&cube].triangle_count() > smooth, "a higher level is finer");
    assert!(s.execute("modifier.set", &json!({"index": 0, "settings": {"level": 7}})).is_err());
    s.execute("mode.edit", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["faces"], 6, "Edit mode still edits the cube's six faces");
}

#[test]
fn solidify_then_subdivision_makes_a_smooth_thick_plane() {
    let mut s = Session::new();
    s.execute("object.addPlane", &json!({})).unwrap();
    let plane = *s.selection.last().unwrap();
    let flat = s.meshes[&plane].triangle_count();
    s.execute("modifier.add", &json!({"type": "solidify", "settings": {"thickness": 0.05}})).unwrap();
    let slab = s.meshes[&plane].triangle_count();
    assert!(slab > flat * 2, "two faces and a rim");
    s.execute("modifier.add", &json!({"type": "subdivision", "settings": {"level": 1}})).unwrap();
    assert!(s.meshes[&plane].triangle_count() > slab, "the slab is smoothed");
    assert!(s.execute("modifier.set", &json!({"index": 0, "settings": {"offset": 3}})).is_err());
}

fn enclosed(mesh: &TriMesh) -> f32 {
    let p = |i: u32| mesh.positions[i as usize];
    mesh.indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| p(a).dot(p(b).cross(p(c))) / 6.0).sum()
}

#[test]
fn a_boolean_follows_its_cutter_as_it_moves_and_lets_go_when_it_is_deleted() {
    let mut s = Session::new();
    s.execute("object.addCube", &json!({})).unwrap();
    let body = *s.selection.last().unwrap();
    let whole = enclosed(&s.meshes[&body]);
    s.execute("object.addCube", &json!({})).unwrap();
    let cutter = *s.selection.last().unwrap();
    s.execute("object.move", &json!({"by": [1.0, 1.0, 1.0]})).unwrap();

    let cut = json!({"id": body.get(), "type": "boolean", "settings": {"object": cutter.get()}});
    s.execute("modifier.add", &cut).unwrap();
    let corner = enclosed(&s.meshes[&body]);
    assert!(corner < whole && corner > whole / 2.0, "the cutter takes a corner out");

    s.execute("object.move", &json!({"ids": [cutter.get()], "by": [0.0, 0.0, 5.0]})).unwrap();
    assert!((enclosed(&s.meshes[&body]) - whole).abs() < whole * 1e-3, "moved away, the cutter takes nothing");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!((enclosed(&s.meshes[&body]) - corner).abs() < whole * 1e-3, "undo puts the cut back");

    assert!(s.execute("modifier.add", &json!({"id": body.get(), "type": "boolean", "settings": {"object": body.get()}})).is_err());
    let back = json!({"id": cutter.get(), "type": "boolean", "settings": {"object": body.get()}});
    assert!(s.execute("modifier.add", &back).is_err(), "two objects can't cut each other");

    s.execute("object.delete", &json!({"id": cutter.get()})).unwrap();
    assert!((enclosed(&s.meshes[&body]) - whole).abs() < whole * 1e-3, "with the cutter gone the body is whole again");
    assert_eq!(s.stack_json(body)["modifiers"][0]["object"], cutter.get(), "the modifier keeps its setting");
}

#[test]
fn seams_cut_a_cube_into_pieces_on_the_texture_and_a_project_keeps_them() {
    let mut s = Session::new();
    let cube = s.execute("object.addCube", &json!({})).unwrap()["id"].clone();
    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("mesh.selectEdges", &json!({})).unwrap();
    assert!(s.execute("mesh.markSeam", &json!({})).is_err(), "nothing is selected");
    let fresh = edit(&mut s);
    assert_eq!((fresh["seams"].as_u64(), fresh["unwrapped"].as_u64()), (Some(0), Some(0)));

    // Unwrapped with no seam, the cube closes up on itself and is reported so.
    let closed = s.execute("mesh.unwrap", &json!({})).unwrap();
    assert_eq!((closed["charts"].as_u64(), closed["closed"].as_u64()), (Some(1), Some(1)));
    assert_eq!(edit(&mut s)["unwrapped"], fresh["faces"], "every face has a place on the texture");
    assert!(s.execute("mesh.unwrap", &json!({"margin": 0.9})).is_err(), "a margin wider than the pieces is refused");

    // Every edge a seam: six separate squares, each inside the texture square.
    s.execute("object.selectAll", &json!({})).unwrap();
    let marked = s.execute("mesh.markSeam", &json!({})).unwrap();
    assert_eq!(marked["changed"], fresh["edges"]);
    assert!(s.execute("mesh.markSeam", &json!({})).is_err(), "they are seams already");
    let cut = s.execute("mesh.unwrap", &json!({"margin": 0.05})).unwrap();
    assert_eq!((cut["charts"].as_u64(), cut["closed"].as_u64()), (Some(6), Some(0)));
    let uvs = s.call("mesh.uvs", &json!({})).unwrap();
    assert_eq!(uvs["missing"], json!(0));
    let corners: Vec<f64> = uvs["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| f.as_array().into_iter().flatten())
        .flat_map(|p| p.as_array().into_iter().flatten())
        .filter_map(Value::as_f64)
        .collect();
    assert_eq!(corners.len(), 6 * 4 * 2);
    assert!(corners.iter().all(|c| (0.0..=1.0).contains(c)), "every corner lies on the texture square");

    // A project keeps the seams and the places, and undo takes the unwrap back.
    s.execute("mode.object", &json!({})).unwrap();
    let bytes = s.save_project().unwrap();
    let mut opened = Session::new();
    assert!(opened.open_project(&bytes).unwrap().is_empty());
    opened.execute("object.select", &json!({"ids": [cube]})).unwrap();
    opened.execute("mode.edit", &json!({})).unwrap();
    let reopened = edit(&mut opened);
    assert_eq!((reopened["seams"].clone(), reopened["unwrapped"].clone()), (fresh["edges"].clone(), fresh["faces"].clone()));
    assert_eq!(opened.call("mesh.uvs", &json!({})).unwrap(), uvs);

    s.execute("mode.edit", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.call("mesh.uvs", &json!({})).unwrap()["faces"].as_array().map(Vec::len), Some(6), "undo brings back the closed layout");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(edit(&mut s)["seams"], json!(0), "and then takes the seams off");
}
