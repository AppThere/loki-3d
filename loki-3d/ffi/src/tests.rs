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
