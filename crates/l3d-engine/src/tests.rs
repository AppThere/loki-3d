use serde_json::json;

use super::*;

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
