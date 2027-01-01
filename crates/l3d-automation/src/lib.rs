//! Loki 3D's headless automation: an MCP server over the same engine commands the app runs.
//!
//! [`Mcp`] serves three tools over one [`Session`]: `list_commands` (every command, with its params and whether it
//! can run now), `run_command` (runs one by id) and `query` (reads the scene, the selection, the undo history and the
//! document). Files are opened and saved with the `file.open` and `file.save` commands, which reach only the
//! automation folders the session was given: `loki3d-cli mcp` refuses to start without both folders.

use craft_mcp_server::{Effect, Info, Server, Tools, object, string, text_result, tool};
use l3d_engine::{Roots, Session};
use serde_json::{Value, json};

/// The longest request line the server reads, in bytes.
pub const MAX_LINE: usize = 16 << 20;

/// The read-only methods `query` answers.
const QUERIES: [&str; 6] = ["engine.version", "scene.objects", "session.selection", "session.history", "session.mode", "session.document"];

/// The tools, over one headless session.
pub struct Mcp {
    session: Session,
    roots: String,
}

impl Mcp {
    /// A server over a new, empty document whose files are kept inside `roots`.
    pub fn new(roots: Roots) -> Self {
        let described = roots.describe();
        let mut session = Session::new();
        session.set_file_roots(roots);
        Self { session, roots: described }
    }

    /// The session, for tests.
    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }

    /// The MCP server over these tools.
    pub fn server(self) -> Server<Self> {
        let info = Info { name: "loki3d", title: l3d_engine::APP_NAME, version: env!("CARGO_PKG_VERSION"), max_line: MAX_LINE };
        Server::new(info, self)
    }
}

fn answer(result: Result<Value, String>) -> Value {
    match result {
        Ok(value) => text_result(value.to_string(), false),
        Err(e) => text_result(e, true),
    }
}

impl Tools for Mcp {
    fn instructions(&self) -> String {
        format!(
            "Loki 3D, a 3D modeller, running without a window on one document. Call list_commands to see what can be \
             done, run_command to do it, and query to read the scene. Every command that changes the document is one undo \
             step (edit.undo, edit.redo). file.open and file.save name files, which must be inside the automation folders: \
             {}.",
            self.roots
        )
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool(
                "list_commands",
                "List commands",
                "Every command: its id, label, params, shortcut, whether it makes an undo step, and whether it can run now and if not why.",
                object(json!({}), &[]),
                Effect::ReadOnly,
            ),
            tool(
                "run_command",
                "Run a command",
                "Runs one command by id with its params, as list_commands describes them. file.open replaces the document; \
                 file.save writes a file inside the automation folders.",
                object(
                    json!({"command": string("The command's id, such as object.move"), "params": {"type": "object", "description": "The command's params"}}),
                    &["command"],
                ),
                Effect::Files,
            ),
            tool(
                "query",
                "Read the document",
                "Reads one part of the document: scene.objects, session.selection, session.history, session.mode, session.document or engine.version.",
                object(json!({"method": {"type": "string", "enum": QUERIES, "description": "What to read"}}), &["method"]),
                Effect::ReadOnly,
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "list_commands" => answer(self.session.call("engine.commands", &json!({}))),
            "run_command" => {
                let params = json!({"command": args.get("command").cloned().unwrap_or(Value::Null), "params": args.get("params").cloned().unwrap_or_else(|| json!({}))});
                answer(self.session.call("engine.execute", &params))
            }
            "query" => match args.get("method").and_then(Value::as_str).filter(|m| QUERIES.contains(m)) {
                Some(method) => answer(self.session.call(method, &json!({}))),
                None => text_result(format!("query reads one of {}", QUERIES.join(", ")), true),
            },
            other => text_result(format!("there is no tool {other}"), true),
        }
    }
}

#[cfg(test)]
mod tests;
