//! The command registry: every action a menu, a tool, a shortcut, the CLI or an agent can take.

use l3d_core::Id;
use serde_json::{Value, json};

use crate::{Mode, Session};

/// One command: what the front ends show, when it can run, and what it does.
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Where it sits in the menus, as `Menu/Item`.
    pub menu: &'static str,
    pub shortcut: &'static str,
    /// The params it takes, in the Loki params-doc grammar the kit's forms read; empty for none.
    pub params: &'static str,
    /// `Ok` when it can run now, or why not.
    pub enabled: fn(&Session) -> Result<(), String>,
    pub run: fn(&mut Session, &Value) -> Result<Value, String>,
}

impl CommandSpec {
    /// The command as `engine.commands` lists it.
    pub(crate) fn describe(&self, session: &Session) -> Value {
        let enabled = (self.enabled)(session);
        json!({
            "id": self.id,
            "label": self.label,
            "menu": self.menu,
            "shortcut": self.shortcut,
            "params": self.params,
            "enabled": enabled.is_ok(),
            "disabled_reason": enabled.err(),
        })
    }
}

fn always(_: &Session) -> Result<(), String> {
    Ok(())
}

fn not_built(what: &str) -> Result<(), String> {
    Err(format!("{what} isn't built yet"))
}

fn switch(session: &mut Session, mode: Mode) -> Result<Value, String> {
    session.mode = mode;
    Ok(json!({"mode": mode.name()}))
}

fn id_param(params: &Value) -> Result<Id, String> {
    params.get("id").and_then(Value::as_u64).map(Id::from_raw).ok_or_else(|| "needs an object \"id\"".to_owned())
}

/// Every command, in menu order.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "mode.object",
        label: "Object mode",
        menu: "Mode/Object",
        shortcut: "",
        params: "",
        enabled: always,
        run: |s, _| switch(s, Mode::Object),
    },
    CommandSpec {
        id: "mode.edit",
        label: "Edit mode",
        menu: "Mode/Edit",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Edit mode"),
        run: |s, _| switch(s, Mode::Edit),
    },
    CommandSpec {
        id: "mode.sculpt",
        label: "Sculpt mode",
        menu: "Mode/Sculpt",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Sculpt mode"),
        run: |s, _| switch(s, Mode::Sculpt),
    },
    CommandSpec {
        id: "mode.paint",
        label: "Paint mode",
        menu: "Mode/Paint",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Paint mode"),
        run: |s, _| switch(s, Mode::Paint),
    },
    CommandSpec {
        id: "mode.pose",
        label: "Pose mode",
        menu: "Mode/Pose",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Pose mode"),
        run: |s, _| switch(s, Mode::Pose),
    },
    CommandSpec {
        id: "object.addEmpty",
        label: "Add empty",
        menu: "Add/Empty",
        shortcut: "",
        params: "name: string (optional)",
        enabled: always,
        run: |s, p| {
            let id = s.add_empty(p.get("name").and_then(Value::as_str));
            Ok(json!({"id": id.get()}))
        },
    },
    CommandSpec {
        id: "object.delete",
        label: "Delete object",
        menu: "Object/Delete",
        shortcut: "Delete",
        params: "id: integer",
        enabled: |s| if s.scene.objects().is_empty() { Err("there are no objects".to_owned()) } else { Ok(()) },
        run: |s, p| {
            let id = id_param(p)?;
            s.scene.remove(id).map_err(|e| e.to_string())?;
            Ok(json!({"deleted": id.get()}))
        },
    },
];
