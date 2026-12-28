//! Loki 3D's engine: the session that owns a document, and the commands that change it.
//!
//! Every front end (the Compose app through the C ABI, and later the CLI and MCP server in l3d-automation) reaches
//! the engine through [`Session::call`]: a method name and JSON params in, a JSON result or the engine's reason out.
//! The methods are the control protocol the other Loki engines answer:
//!
//! * `engine.version`: `{"name", "version"}`.
//! * `engine.commands`: every command, with `id`, `label`, `menu`, `params`, `shortcut`, `enabled` and
//!   `disabled_reason`.
//! * `engine.execute`: `{"command": id, "params": {…}}` runs a command.
//! * `scene.objects`: the scene's objects, in order: `{"id", "name", "kind", "parent"}`.
//!
//! Only the start of the scene and the modes exist so far. Undo, selection and the tools come in phase 1 of the plan.

use l3d_core::{Id, ObjectKind, Scene, Transform};
use serde_json::{Value, json};

mod commands;

pub use commands::{COMMANDS, CommandSpec};

/// The app's name, as the front ends show it.
pub const APP_NAME: &str = "Loki 3D";

/// What the pen and pointer do in the viewport. Object mode is the only one built so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Object,
    Edit,
    Sculpt,
    Paint,
    Pose,
}

impl Mode {
    /// The name the command interface uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Edit => "edit",
            Self::Sculpt => "sculpt",
            Self::Paint => "paint",
            Self::Pose => "pose",
        }
    }
}

/// One open document and the state of its window.
#[derive(Debug)]
pub struct Session {
    scene: Scene,
    mode: Mode,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// A session with an empty scene, in object mode.
    pub fn new() -> Self {
        Self { scene: Scene::new(), mode: Mode::Object }
    }

    /// The document's scene.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The current mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Runs a control-protocol method; the result, or the engine's reason in words a person can read.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        match method {
            "engine.version" => Ok(json!({"name": APP_NAME, "version": env!("CARGO_PKG_VERSION")})),
            "engine.commands" => Ok(Value::Array(COMMANDS.iter().map(|c| c.describe(self)).collect())),
            "engine.execute" => {
                let id = params.get("command").and_then(Value::as_str).ok_or("engine.execute needs a \"command\" id")?;
                let args = params.get("params").cloned().unwrap_or_else(|| json!({}));
                if !args.is_object() {
                    return Err(format!("the params of {id} must be an object"));
                }
                self.execute(id, &args)
            }
            "scene.objects" => Ok(self.objects_json()),
            "session.mode" => Ok(json!({"mode": self.mode.name()})),
            other => Err(format!("there is no method {other}")),
        }
    }

    /// Runs one command by id, if it can run now.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        let spec = COMMANDS.iter().find(|c| c.id == id).ok_or_else(|| format!("there is no command {id}"))?;
        (spec.enabled)(self)?;
        (spec.run)(self, params)
    }

    fn objects_json(&self) -> Value {
        Value::Array(
            self.scene
                .objects()
                .iter()
                .map(|o| json!({"id": o.id.get(), "name": o.name, "kind": o.kind.name(), "parent": o.parent.map(Id::get)}))
                .collect(),
        )
    }

    fn add_empty(&mut self, name: Option<&str>) -> Id {
        let name = name.map_or_else(|| format!("Empty {}", self.scene.objects().len() + 1), str::to_owned);
        self.scene.add(name, ObjectKind::Empty, Transform::IDENTITY)
    }
}

#[cfg(test)]
mod tests;
