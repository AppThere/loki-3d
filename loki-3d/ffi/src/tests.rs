use std::ffi::{CStr, CString};

use super::*;

fn call(s: *mut LokiSession, method: &str, params: Option<&str>) -> Value {
    let m = CString::new(method).unwrap();
    let p = params.map(|p| CString::new(p).unwrap());
    // SAFETY: valid session and NUL-terminated strings.
    let out = unsafe { loki_call(s, m.as_ptr(), p.as_ref().map_or(ptr::null(), |p| p.as_ptr())) };
    assert!(!out.is_null());
    // SAFETY: just returned by `loki_call`.
    let v = serde_json::from_str(unsafe { CStr::from_ptr(out) }.to_str().unwrap()).unwrap();
    // SAFETY: returned by `loki_call`, freed once.
    unsafe { loki_string_free(out) };
    v
}

#[test]
fn commands_are_listed_with_the_fields_the_kit_reads() {
    let s = loki_session_new();
    let r = call(s, "engine.commands", None);
    assert_eq!(r["ok"], true, "{r}");
    for c in r["result"].as_array().unwrap() {
        assert!(c["id"].is_string() && c["label"].is_string() && c["params"].is_string() && c["menu"].is_string(), "{c}");
    }
    // SAFETY: from `loki_session_new`, freed once.
    unsafe { loki_session_free(s) };
}

#[test]
fn hostile_arguments_are_errors_not_crashes() {
    let s = loki_session_new();
    assert!(!s.is_null());
    assert_eq!(call(s, "engine.execute", Some("not json"))["ok"], false);
    assert_eq!(call(s, "engine.execute", Some(r#"{"command":"no.such.command"}"#))["ok"], false);
    assert_eq!(call(s, "engine.execute", Some(r#"{"command":42,"params":[1,2]}"#))["ok"], false);
    assert_eq!(call(s, "engine.execute", Some(r#"{"command":"object.delete","params":{"id":-1}}"#))["ok"], false);
    assert_eq!(call(s, "no.such.method", None)["ok"], false);
    // SAFETY: null arguments are part of the contract.
    unsafe {
        let out = loki_call(ptr::null_mut(), ptr::null(), ptr::null());
        assert!(!out.is_null());
        loki_string_free(out);
        let bad = [0xffu8, 0xfe, 0];
        let out = loki_call(s, bad.as_ptr().cast(), ptr::null());
        assert!(!out.is_null());
        loki_string_free(out);
        assert!(loki_render_page(s, u32::MAX, f32::NAN, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()).is_null());
        loki_session_free(ptr::null_mut());
        loki_buffer_free(ptr::null_mut(), 0);
        loki_session_free(s);
    }
}

#[test]
fn command_state_names_what_cannot_run_and_why() {
    let s = loki_session_new();
    let r = call(s, "loki.commandState", None);
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["result"]["disabled"]["mode.sculpt"].is_string(), "{r}");
    assert!(r["result"]["disabled"].get("mode.object").is_none(), "{r}");
    assert_eq!(call(s, "loki.uiRequests", None)["result"], json!([]));
    // SAFETY: from `loki_session_new`, freed once.
    unsafe { loki_session_free(s) };
}

#[test]
fn a_view_takes_packed_input_and_hands_out_frames_only_when_changed() {
    let s = loki_session_new();
    let r = call(s, "viewport.attach", Some(r#"{"width":64,"height":48,"scale":1}"#));
    assert_eq!(r["ok"], true, "{r}");
    let view = r["result"]["viewport"].as_u64().unwrap();
    let yaw = |s| call(s, "viewport.camera", Some(&format!(r#"{{"viewport":{view}}}"#)))["result"]["yaw"].as_f64().unwrap();
    let before = yaw(s);
    let mut down = l3d_engine::input::InputSample::new(1, l3d_engine::input::Device::Mouse, l3d_engine::input::Phase::Down, 10.0, 10.0);
    down.buttons = l3d_engine::input::PRIMARY;
    let mut drag = down;
    (drag.phase, drag.x) = (l3d_engine::input::Phase::Move, 40.0);
    let bytes: Vec<u8> = [down, drag].iter().flat_map(|s| s.to_bytes()).collect();
    // SAFETY: two whole samples.
    assert_eq!(unsafe { l3d_input(view, bytes.as_ptr(), 2) }, 0);
    assert!((yaw(s) - before).abs() > 0.1, "the drag orbited the view");
    // SAFETY: a short count for the bytes given is refused before reading, and null with a count is refused.
    unsafe {
        assert_eq!(l3d_input(view, ptr::null(), 1), -1);
        assert_eq!(l3d_input(u64::MAX, bytes.as_ptr(), 1), -1);
    }

    let (mut w, mut h) = (u32::MAX, u32::MAX);
    // SAFETY: valid out-pointers.
    let first = unsafe { l3d_viewport_frame(view, &mut w, &mut h) };
    if first.is_null() {
        let stats = call(s, "viewport.stats", Some(&format!(r#"{{"viewport":{view}}}"#)));
        assert!(stats["result"]["error"].is_string(), "a frame that wasn't drawn says why: {stats}");
    } else {
        assert_eq!((w, h), (64, 48));
        // SAFETY: the buffer and its length, freed once.
        unsafe { loki_buffer_free(first, w as usize * h as usize * 4) };
        // SAFETY: valid out-pointers.
        assert!(unsafe { l3d_viewport_frame(view, &mut w, &mut h) }.is_null(), "nothing changed");
        assert_eq!((w, h), (0, 0));
    }
    assert_eq!(l3d_viewport_present(view), -1, "no window surface, so frames come from l3d_viewport_frame");
    // SAFETY: from `loki_session_new`, freed once.
    unsafe { loki_session_free(s) };
    // SAFETY: null out-pointers are allowed.
    assert!(unsafe { l3d_viewport_frame(view, ptr::null_mut(), ptr::null_mut()) }.is_null(), "the view closed with its session");
    assert_eq!(l3d_viewport_present(view), -2, "a closed view can't present");
}
