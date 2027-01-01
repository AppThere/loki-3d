use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;

/// A fresh folder for one test, under the system's temporary folder.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("l3d-automation-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn server(dir: &std::path::Path) -> Server<Mcp> {
    Mcp::new(Roots::required(&[dir.to_path_buf()], &[dir.to_path_buf()]).unwrap()).server()
}

/// Sends one request and answers the reply's `result`.
fn send(server: &mut Server<Mcp>, id: u64, method: &str, params: Value) -> Value {
    let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
    let reply: Value = serde_json::from_str(&server.handle_line(&line).unwrap()).unwrap();
    reply["result"].clone()
}

fn tool(server: &mut Server<Mcp>, name: &str, args: Value) -> (bool, Value) {
    let result = send(server, 9, "tools/call", json!({"name": name, "arguments": args}));
    let text = result["content"][0]["text"].as_str().unwrap().to_owned();
    (result["isError"] == true, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn start(server: &mut Server<Mcp>) {
    send(server, 1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    server.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
}

#[test]
fn an_agent_builds_saves_and_reopens_a_document_inside_its_folder() {
    let dir = folder("round-trip");
    let mut s = server(&dir);
    start(&mut s);
    let names: Vec<_> = send(&mut s, 2, "tools/list", json!({}))["tools"].as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names.len(), 3);

    let (err, added) = tool(&mut s, "run_command", json!({"command": "object.addEmpty", "params": {"name": "Stand"}}));
    assert!(!err, "{added}");
    let (err, _) = tool(&mut s, "run_command", json!({"command": "object.move", "params": {"by": [1.0, 0.0, 0.0]}}));
    assert!(!err);
    let path = dir.join("scene.loki3d");
    let (err, saved) = tool(&mut s, "run_command", json!({"command": "file.save", "params": {"path": path.to_str().unwrap()}}));
    assert!(!err, "{saved}");
    assert!(path.exists());

    let (_, _) = tool(&mut s, "run_command", json!({"command": "object.delete", "params": {}}));
    let (err, opened) = tool(&mut s, "run_command", json!({"command": "file.open", "params": {"path": path.to_str().unwrap()}}));
    assert!(!err, "{opened}");
    let (_, objects) = tool(&mut s, "query", json!({"method": "scene.objects"}));
    assert_eq!(objects[0]["id"], added["id"], "the reopened object keeps its id");
    assert!(objects[0]["transform"]["translation"][0].as_f64().unwrap() > 0.5, "and where it was moved");
    let (_, document) = tool(&mut s, "query", json!({"method": "session.document"}));
    assert!(document["path"].as_str().is_some());

    // Saved again with no path, it goes back to the same project.
    let (err, _) = tool(&mut s, "run_command", json!({"command": "file.save", "params": {}}));
    assert!(!err);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_path_outside_the_folders_is_refused_and_nothing_is_written() {
    let dir = folder("inside");
    let outside = folder("outside");
    let mut s = server(&dir);
    start(&mut s);
    let target = outside.join("escape.glb");
    let (err, message) = tool(&mut s, "run_command", json!({"command": "file.save", "params": {"path": target.to_str().unwrap()}}));
    assert!(err, "{message}");
    assert!(!target.exists());
    let sneaky = dir.join("..").join(outside.file_name().unwrap()).join("escape.glb");
    let (err, _) = tool(&mut s, "run_command", json!({"command": "file.save", "params": {"path": sneaky.to_str().unwrap()}}));
    assert!(err);
    assert!(!target.exists());
    let (err, _) = tool(&mut s, "run_command", json!({"command": "file.open", "params": {"path": "/etc/passwd.glb"}}));
    assert!(err);
    let (err, _) = tool(&mut s, "run_command", json!({"command": "file.save", "params": {"path": dir.join("notes.txt").to_str().unwrap()}}));
    assert!(err, "an extension Loki 3D doesn't write is refused");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn query_reads_only_the_listed_parts_and_bad_calls_are_tool_errors() {
    let dir = folder("query");
    let mut s = server(&dir);
    start(&mut s);
    assert!(tool(&mut s, "query", json!({"method": "session.history"})).1["undo"].is_array());
    assert!(tool(&mut s, "run_command", json!({"command": "no.such"})).0);
    assert!(tool(&mut s, "run_command", json!({"command": "object.move", "params": {"by": "far"}})).0);
    let _ = std::fs::remove_dir_all(&dir);
}
