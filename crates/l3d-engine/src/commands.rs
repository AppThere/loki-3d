//! The command registry: every action a menu, a tool, a shortcut, the CLI or an agent can take.

use l3d_core::Id;
use l3d_mesh::TriMesh;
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
            s.delete(id)?;
            Ok(json!({"deleted": id.get()}))
        },
    },
    CommandSpec {
        id: "object.addSphere",
        label: "Add sphere",
        menu: "Add/Sphere",
        shortcut: "",
        params: "detail: integer 0..8 (optional, 5); radius: number (optional, 1); name: string (optional)",
        enabled: always,
        run: |s, p| {
            let detail = match p.get("detail") {
                None => 5,
                Some(v) => v.as_u64().and_then(|d| u32::try_from(d).ok()).ok_or("detail must be a whole number from 0 to 8")?,
            };
            let radius = match p.get("radius") {
                None => 1.0,
                Some(v) => v.as_f64().filter(|r| r.is_finite() && *r > 0.0).ok_or("radius must be a positive number")? as f32,
            };
            let mesh = TriMesh::icosphere(radius, detail)?;
            let triangles = mesh.triangle_count();
            let name = p.get("name").and_then(Value::as_str).map_or_else(|| format!("Sphere {}", s.scene.objects().len() + 1), str::to_owned);
            let id = s.add_mesh(name, mesh);
            Ok(json!({"id": id.get(), "triangles": triangles}))
        },
    },
    CommandSpec {
        id: "object.addSmoothCube",
        label: "Add smooth cube",
        menu: "Add/Smooth cube",
        shortcut: "",
        params: "level: integer 0..6 (optional, 2); size: number (optional, 2); name: string (optional)",
        enabled: always,
        run: |s, p| {
            let level = match p.get("level") {
                None => 2,
                Some(v) => v.as_u64().and_then(|l| u32::try_from(l).ok()).ok_or("level must be a whole number from 0 to 6")?,
            };
            let size = match p.get("size") {
                None => 2.0,
                Some(v) => v.as_f64().filter(|r| r.is_finite() && *r > 0.0).ok_or("size must be a positive number")? as f32,
            };
            let mesh = l3d_modifiers::smooth_cube(size, level)?;
            let triangles = mesh.triangle_count();
            let name = p.get("name").and_then(Value::as_str).map_or_else(|| format!("Cube {}", s.scene.objects().len() + 1), str::to_owned);
            let id = s.add_mesh(name, mesh);
            Ok(json!({"id": id.get(), "triangles": triangles}))
        },
    },
    CommandSpec {
        id: "view.frameAll",
        label: "Frame all",
        menu: "View/Frame all",
        shortcut: "Home",
        params: "",
        enabled: has_view,
        run: |s, _| {
            s.active_view()?.with(|v| v.frame_all());
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "view.orbit",
        label: "Orbit view",
        menu: "View/Orbit",
        shortcut: "",
        params: "yaw: number (degrees, optional); pitch: number (degrees, optional)",
        enabled: has_view,
        run: |s, p| {
            let yaw = number(p, "yaw", 0.0)?;
            let pitch = number(p, "pitch", 0.0)?;
            s.active_view()?.with(|v| {
                v.camera.turn(yaw.to_radians(), pitch.to_radians());
                v.changed();
            });
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "view.zoom",
        label: "Zoom view",
        menu: "View/Zoom",
        shortcut: "",
        params: "factor: number (above 1 zooms in)",
        enabled: has_view,
        run: |s, p| {
            let factor = number(p, "factor", 1.0)?;
            if factor <= 0.0 {
                return Err("factor must be above 0".to_owned());
            }
            s.active_view()?.with(|v| {
                v.camera.dolly(1.0 / factor);
                v.changed();
            });
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "view.pan",
        label: "Pan view",
        menu: "View/Pan",
        shortcut: "",
        params: "x: number (points, optional); y: number (points, optional)",
        enabled: has_view,
        run: |s, p| {
            let x = number(p, "x", 0.0)?;
            let y = number(p, "y", 0.0)?;
            s.active_view()?.with(|v| v.pan_points(x, y));
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "view.penTest",
        label: "Pen test",
        menu: "View/Pen test",
        shortcut: "",
        params: "on: boolean (optional; toggles when left out)",
        enabled: has_view,
        run: |s, p| {
            let on = p.get("on").and_then(Value::as_bool);
            let now = s.active_view()?.with(|v| {
                v.pen_test = on.unwrap_or(!v.pen_test);
                v.changed();
                v.pen_test
            });
            Ok(json!({"on": now}))
        },
    },
    CommandSpec {
        id: "view.clearPenTest",
        label: "Clear pen test",
        menu: "View/Clear pen test",
        shortcut: "",
        params: "",
        enabled: has_view,
        run: |s, _| {
            s.active_view()?.with(|v| v.clear_strokes());
            Ok(json!({}))
        },
    },
];

fn has_view(s: &Session) -> Result<(), String> {
    s.active_view().map(|_| ())
}

fn number(params: &Value, key: &str, default: f32) -> Result<f32, String> {
    match params.get(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(|n| n as f32).ok_or_else(|| format!("{key} must be a number")),
    }
}
