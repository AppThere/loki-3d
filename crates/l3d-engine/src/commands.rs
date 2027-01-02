//! The command registry: every action a menu, a tool, a shortcut, the CLI or an agent can take.

use l3d_core::{EulerRot, Id, Mat4, Quat, Transform, Vec2, Vec3};
use l3d_mesh::{EditMesh, ElementKind, TriMesh, shapes};
use l3d_render::{Shading, Tool};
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
    /// The label of the undo step it makes, as the Edit menu names it, or `None` for a command that leaves the
    /// document as it was (modes, the view, undo and redo themselves).
    pub undo: Option<&'static str>,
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
            "undoable": self.undo.is_some(),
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

/// The objects a command acts on: its `ids`, or the selection when it names none.
fn targets(s: &Session, params: &Value) -> Result<Vec<Id>, String> {
    let ids = match params.get("ids") {
        Some(v) => ids_list(s, v)?,
        None => s.selection.clone(),
    };
    if ids.is_empty() {
        return Err("nothing is selected".to_owned());
    }
    Ok(ids)
}

/// A JSON array of object ids, each of which must name an object.
fn ids_list(s: &Session, value: &Value) -> Result<Vec<Id>, String> {
    let list = value.as_array().ok_or("ids must be an array of object ids")?;
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let id = v.as_u64().map(Id::from_raw).ok_or("ids must be an array of object ids")?;
        if s.scene.get(id).is_none() {
            return Err(format!("there is no object {}", id.get()));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// The objects of `ids` that have no ancestor in `ids`: moving a parent already moves its children.
fn outermost(s: &Session, ids: &[Id]) -> Vec<Id> {
    let within = |id: Id| {
        let mut at = s.scene.get(id).and_then(|o| o.parent);
        let mut steps = 0;
        while let Some(p) = at {
            if ids.contains(&p) {
                return true;
            }
            steps += 1;
            if steps > s.scene.objects().len() {
                break;
            }
            at = s.scene.get(p).and_then(|o| o.parent);
        }
        false
    };
    ids.iter().copied().filter(|id| !within(*id)).collect()
}

/// The matrix of the object's parent in the world, or the identity at the top of the scene. A parent scaled to
/// nothing on some axis can't be undone, so children of one can't be placed in the world.
fn parent_matrix(s: &Session, id: Id) -> Result<Mat4, String> {
    let object = s.scene.get(id).ok_or_else(|| format!("there is no object {}", id.get()))?;
    let Some(parent) = object.parent else { return Ok(Mat4::IDENTITY) };
    let m = s.scene.world_matrix(parent).ok_or_else(|| format!("there is no object {}", parent.get()))?;
    if m.determinant().abs() < 1e-12 || !m.is_finite() {
        return Err(format!("{} can't be placed in the world because its parent is scaled to nothing", object.name));
    }
    Ok(m)
}

fn transform_of(s: &Session, id: Id) -> Result<Transform, String> {
    s.scene.get(id).map(|o| o.transform).ok_or_else(|| format!("there is no object {}", id.get()))
}

/// Sets a transform once it is a real one: a change that would leave a number that isn't finite is refused.
fn set(s: &mut Session, id: Id, t: Transform) -> Result<(), String> {
    if !(t.translation.is_finite() && t.rotation.is_finite() && t.scale.is_finite()) {
        return Err("that change would put the object out of reach".to_owned());
    }
    s.scene.set_transform(id, Transform { rotation: t.rotation.normalize(), ..t }).map_err(|e| e.to_string())
}

/// A matrix as a transform: moved, turned and scaled, as far as a matrix with no shear can say.
fn decompose(m: Mat4) -> Result<Transform, String> {
    let (scale, rotation, translation) = m.to_scale_rotation_translation();
    let t = Transform { translation, rotation, scale };
    if !(translation.is_finite() && rotation.is_finite() && scale.is_finite()) {
        return Err("that change would put the object out of reach".to_owned());
    }
    Ok(t)
}

/// Degrees about X, then Y, then Z, as a rotation.
fn euler(degrees: Vec3) -> Quat {
    Quat::from_euler(EulerRot::XYZ, degrees.x.to_radians(), degrees.y.to_radians(), degrees.z.to_radians())
}

/// A transform as the command interface shows it: the rotation in degrees about X, then Y, then Z.
pub(crate) fn transform_json(t: &Transform) -> Value {
    let (x, y, z) = t.rotation.to_euler(EulerRot::XYZ);
    json!({
        "translation": t.translation.to_array(),
        "rotation": [x.to_degrees(), y.to_degrees(), z.to_degrees()],
        "scale": t.scale.to_array(),
    })
}

/// `[x, y, z]` under `key`, if given; every part must be a finite number.
/// A scale's `by`: one factor, or one for each axis; never 0, which would flatten `what` for good.
fn scale_param(params: &Value, what: &str) -> Result<Vec3, String> {
    let by = match params.get("by") {
        Some(Value::Number(n)) => n.as_f64().map(|f| Vec3::splat(f as f32)),
        Some(_) => vec3_param(params, "by")?,
        None => None,
    }
    .filter(|v| v.is_finite())
    .ok_or("needs \"by\": a factor, or one for each axis as [x, y, z]")?;
    if by.x == 0.0 || by.y == 0.0 || by.z == 0.0 {
        return Err(format!("a scale factor of 0 would flatten the {what} for good; use a small number instead"));
    }
    Ok(by)
}

fn vec3_param(params: &Value, key: &str) -> Result<Option<Vec3>, String> {
    let Some(v) = params.get(key) else { return Ok(None) };
    let parts: Vec<f32> = v.as_array().into_iter().flatten().filter_map(Value::as_f64).map(|n| n as f32).collect();
    match parts[..] {
        [x, y, z] if v.as_array().map(Vec::len) == Some(3) && [x, y, z].iter().all(|n| n.is_finite()) => Ok(Some(Vec3::new(x, y, z))),
        _ => Err(format!("{key} must be three numbers, as [x, y, z]")),
    }
}

fn id_param(params: &Value) -> Result<Id, String> {
    params.get("id").and_then(Value::as_u64).map(Id::from_raw).ok_or_else(|| "needs an object \"id\"".to_owned())
}

/// A whole number under `key`, or `default` when left out; the shape checks its range.
fn whole(params: &Value, key: &str, default: u32) -> Result<u32, String> {
    match params.get(key) {
        None => Ok(default),
        Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("{key} must be a whole number")),
    }
}

/// Adds a shape made as polygons, named `name` or after the shape.
fn add_shape(s: &mut Session, params: &Value, noun: &str, make: impl FnOnce(&Value) -> Result<EditMesh, String>) -> Result<Value, String> {
    let shape = make(params)?;
    let faces = shape.face_count();
    let name = params.get("name").and_then(Value::as_str).map_or_else(|| format!("{noun} {}", s.scene.objects().len() + 1), str::to_owned);
    let (id, triangles) = s.add_polygons(name, shape);
    Ok(json!({"id": id.get(), "faces": faces, "triangles": triangles}))
}

/// Every command, in menu order.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "edit.undo",
        label: "Undo",
        menu: "Edit/Undo",
        shortcut: "Ctrl+Z",
        params: "",
        enabled: |s| if s.history.undo_labels().is_empty() { Err("there is nothing to undo".to_owned()) } else { Ok(()) },
        undo: None,
        run: |s, _| Ok(json!({"undid": s.undo()?})),
    },
    CommandSpec {
        id: "edit.redo",
        label: "Redo",
        menu: "Edit/Redo",
        shortcut: "Ctrl+Shift+Z",
        params: "",
        enabled: |s| if s.history.redo_labels().is_empty() { Err("there is nothing to redo".to_owned()) } else { Ok(()) },
        undo: None,
        run: |s, _| Ok(json!({"redid": s.redo()?})),
    },
    CommandSpec {
        id: "file.open",
        label: "Open…",
        menu: "File/Open…",
        shortcut: "Ctrl+O",
        params: "path: string (a .loki3d, .glb, .gltf, .usda, .usdc or .usdz file inside the automation folders)",
        enabled: always,
        undo: None,
        run: |s, p| s.open_file(p),
    },
    CommandSpec {
        id: "file.save",
        label: "Save",
        menu: "File/Save",
        shortcut: "Ctrl+S",
        params: "path: string (optional; the project it was opened from or last saved as when left out; its extension picks the kind of file)",
        enabled: always,
        undo: None,
        run: |s, p| s.save_file(p),
    },
    CommandSpec {
        id: "mode.object",
        label: "Object mode",
        menu: "Mode/Object",
        shortcut: "",
        params: "",
        enabled: always,
        undo: None,
        run: |s, _| switch(s, Mode::Object),
    },
    CommandSpec {
        id: "mode.edit",
        label: "Edit mode",
        menu: "Mode/Edit",
        shortcut: "",
        params: "",
        enabled: Session::can_edit,
        undo: None,
        run: |s, _| s.enter_edit(),
    },
    CommandSpec {
        id: "mode.sculpt",
        label: "Sculpt mode",
        menu: "Mode/Sculpt",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Sculpt mode"),
        undo: None,
        run: |s, _| switch(s, Mode::Sculpt),
    },
    CommandSpec {
        id: "mode.paint",
        label: "Paint mode",
        menu: "Mode/Paint",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Paint mode"),
        undo: None,
        run: |s, _| switch(s, Mode::Paint),
    },
    CommandSpec {
        id: "mode.pose",
        label: "Pose mode",
        menu: "Mode/Pose",
        shortcut: "",
        params: "",
        enabled: |_| not_built("Pose mode"),
        undo: None,
        run: |s, _| switch(s, Mode::Pose),
    },
    CommandSpec {
        id: "object.addEmpty",
        label: "Add empty",
        menu: "Add/Empty",
        shortcut: "",
        params: "name: string (optional)",
        enabled: always,
        undo: Some("Add empty"),
        run: |s, p| {
            let id = s.add_empty(p.get("name").and_then(Value::as_str));
            Ok(json!({"id": id.get()}))
        },
    },
    CommandSpec {
        id: "object.delete",
        label: "Delete",
        menu: "Object/Delete",
        shortcut: "Delete",
        params: "id: integer (optional); ids: array of integer (optional; the selection when both are left out)",
        enabled: |s| {
            if s.mode == Mode::Edit {
                Err("deleting vertices, edges and faces isn't built yet; leave Edit mode to delete objects".to_owned())
            } else if s.scene.objects().is_empty() {
                Err("there are no objects".to_owned())
            } else {
                Ok(())
            }
        },
        undo: Some("Delete"),
        run: |s, p| {
            let ids = match p.get("id") {
                Some(_) => vec![id_param(p)?],
                None => targets(s, p)?,
            };
            for id in &ids {
                s.delete(*id)?;
            }
            Ok(json!({"deleted": ids.iter().map(|id| id.get()).collect::<Vec<_>>()}))
        },
    },
    CommandSpec {
        id: "object.addPlane",
        label: "Add plane",
        menu: "Add/Mesh/Plane",
        shortcut: "",
        params: "size: number (optional, 2); name: string (optional)",
        enabled: always,
        undo: Some("Add plane"),
        run: |s, p| add_shape(s, p, "Plane", |p| shapes::plane(number(p, "size", 2.0)?)),
    },
    CommandSpec {
        id: "object.addCube",
        label: "Add cube",
        menu: "Add/Mesh/Cube",
        shortcut: "",
        params: "size: number (optional, 2); name: string (optional)",
        enabled: always,
        undo: Some("Add cube"),
        run: |s, p| add_shape(s, p, "Cube", |p| shapes::cube(number(p, "size", 2.0)?)),
    },
    CommandSpec {
        id: "object.addCircle",
        label: "Add circle",
        menu: "Add/Mesh/Circle",
        shortcut: "",
        params: "radius: number (optional, 1); segments: integer 3..512 (optional, 32); name: string (optional)",
        enabled: always,
        undo: Some("Add circle"),
        run: |s, p| add_shape(s, p, "Circle", |p| shapes::circle(number(p, "radius", 1.0)?, whole(p, "segments", 32)?)),
    },
    CommandSpec {
        id: "object.addUvSphere",
        label: "Add UV sphere",
        menu: "Add/Mesh/UV sphere",
        shortcut: "",
        params: "radius: number (optional, 1); segments: integer 3..512 (optional, 32); rings: integer 2..256 (optional, 16); name: string (optional)",
        enabled: always,
        undo: Some("Add UV sphere"),
        run: |s, p| add_shape(s, p, "Sphere", |p| shapes::uv_sphere(number(p, "radius", 1.0)?, whole(p, "segments", 32)?, whole(p, "rings", 16)?)),
    },
    CommandSpec {
        id: "object.addIcoSphere",
        label: "Add ico sphere",
        menu: "Add/Mesh/Ico sphere",
        shortcut: "",
        params: "radius: number (optional, 1); detail: integer 0..5 (optional, 2); name: string (optional)",
        enabled: always,
        undo: Some("Add ico sphere"),
        run: |s, p| add_shape(s, p, "Ico sphere", |p| shapes::ico_sphere(number(p, "radius", 1.0)?, whole(p, "detail", 2)?)),
    },
    CommandSpec {
        id: "object.addCylinder",
        label: "Add cylinder",
        menu: "Add/Mesh/Cylinder",
        shortcut: "",
        params: "radius: number (optional, 1); depth: number (optional, 2); segments: integer 3..512 (optional, 32); name: string (optional)",
        enabled: always,
        undo: Some("Add cylinder"),
        run: |s, p| add_shape(s, p, "Cylinder", |p| shapes::cylinder(number(p, "radius", 1.0)?, number(p, "depth", 2.0)?, whole(p, "segments", 32)?)),
    },
    CommandSpec {
        id: "object.addCone",
        label: "Add cone",
        menu: "Add/Mesh/Cone",
        shortcut: "",
        params: "radius: number (optional, 1); depth: number (optional, 2); segments: integer 3..512 (optional, 32); name: string (optional)",
        enabled: always,
        undo: Some("Add cone"),
        run: |s, p| add_shape(s, p, "Cone", |p| shapes::cone(number(p, "radius", 1.0)?, number(p, "depth", 2.0)?, whole(p, "segments", 32)?)),
    },
    CommandSpec {
        id: "object.addTorus",
        label: "Add torus",
        menu: "Add/Mesh/Torus",
        shortcut: "",
        params: "ring: number (optional, 1); tube: number (optional, 0.25); segments: integer 3..512 (optional, 48); rings: integer 3..256 (optional, 12); name: string (optional)",
        enabled: always,
        undo: Some("Add torus"),
        run: |s, p| {
            add_shape(s, p, "Torus", |p| {
                shapes::torus(number(p, "ring", 1.0)?, number(p, "tube", 0.25)?, whole(p, "segments", 48)?, whole(p, "rings", 12)?)
            })
        },
    },
    CommandSpec {
        id: "object.addGrid",
        label: "Add grid",
        menu: "Add/Mesh/Grid",
        shortcut: "",
        params: "size: number (optional, 2); x_cuts: integer 1..500 (optional, 10); z_cuts: integer 1..500 (optional, 10); name: string (optional)",
        enabled: always,
        undo: Some("Add grid"),
        run: |s, p| add_shape(s, p, "Grid", |p| shapes::grid(number(p, "size", 2.0)?, whole(p, "x_cuts", 10)?, whole(p, "z_cuts", 10)?)),
    },
    CommandSpec {
        id: "object.addSphere",
        label: "Add sphere",
        menu: "Add/Sphere",
        shortcut: "",
        params: "detail: integer 0..8 (optional, 5); radius: number (optional, 1); name: string (optional)",
        enabled: always,
        undo: Some("Add sphere"),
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
        undo: Some("Add smooth cube"),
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
        id: "object.select",
        label: "Select",
        menu: "Select/Objects",
        shortcut: "",
        params: "ids: array of integer; extend: boolean (optional, false: adds to the selection instead of replacing it)",
        enabled: |s| if s.mode == Mode::Edit { Err("leave Edit mode to select objects".to_owned()) } else { Ok(()) },
        undo: None,
        run: |s, p| {
            let ids = ids_list(s, p.get("ids").ok_or("needs the \"ids\" to select")?)?;
            if !p.get("extend").and_then(Value::as_bool).unwrap_or(false) {
                s.selection.clear();
            }
            for id in ids {
                s.selection.retain(|x| *x != id);
                s.selection.push(id);
            }
            Ok(s.selection_json())
        },
    },
    CommandSpec {
        id: "object.selectAll",
        label: "Select all",
        menu: "Select/All",
        shortcut: "Ctrl+A",
        params: "",
        enabled: always,
        undo: None,
        run: |s, _| {
            if s.mode == Mode::Edit {
                s.select_all_elements(true);
                return Ok(s.edit_json());
            }
            let active = s.selection.last().copied();
            s.selection = s.scene.objects().iter().map(|o| o.id).filter(|id| Some(*id) != active).chain(active).collect();
            Ok(s.selection_json())
        },
    },
    CommandSpec {
        id: "object.selectNone",
        label: "Select none",
        menu: "Select/None",
        shortcut: "Alt+A",
        params: "",
        enabled: always,
        undo: None,
        run: |s, _| {
            if s.mode == Mode::Edit {
                s.select_all_elements(false);
                return Ok(s.edit_json());
            }
            s.selection.clear();
            Ok(s.selection_json())
        },
    },
    CommandSpec {
        id: "mesh.selectVertices",
        label: "Select vertices",
        menu: "Select/Vertices",
        shortcut: "",
        params: "",
        enabled: |s| s.editing().map(|_| ()),
        undo: None,
        run: |s, _| s.set_element_kind(ElementKind::Vertex),
    },
    CommandSpec {
        id: "mesh.selectEdges",
        label: "Select edges",
        menu: "Select/Edges",
        shortcut: "",
        params: "",
        enabled: |s| s.editing().map(|_| ()),
        undo: None,
        run: |s, _| s.set_element_kind(ElementKind::Edge),
    },
    CommandSpec {
        id: "mesh.selectFaces",
        label: "Select faces",
        menu: "Select/Faces",
        shortcut: "",
        params: "",
        enabled: |s| s.editing().map(|_| ()),
        undo: None,
        run: |s, _| s.set_element_kind(ElementKind::Face),
    },
    CommandSpec {
        id: "mesh.select",
        label: "Select elements",
        menu: "Select/Elements",
        shortcut: "",
        params: "ids: array of integer (vertices, edges or faces, whichever Edit mode is selecting, as mesh.elements lists them); extend: boolean (optional, false: adds to the selection instead of replacing it)",
        enabled: |s| s.editing().map(|_| ()),
        undo: None,
        run: |s, p| {
            let elements = s.elements_by_number(p.get("ids").ok_or("needs the \"ids\" to select")?)?;
            s.select_elements(&elements, p.get("extend").and_then(Value::as_bool).unwrap_or(false));
            Ok(s.edit_json())
        },
    },
    CommandSpec {
        id: "mesh.move",
        label: "Move elements",
        menu: "Mesh/Transform/Move",
        shortcut: "",
        params: "by: [number, number, number] (metres, along the world's axes; moves what the selected vertices, edges or faces cover)",
        enabled: Session::can_transform_elements,
        undo: Some("Move"),
        run: |s, p| {
            let by = vec3_param(p, "by")?.ok_or("needs \"by\": how far to move, as [x, y, z]")?;
            s.transform_elements(|_| Mat4::from_translation(by))
        },
    },
    CommandSpec {
        id: "mesh.rotate",
        label: "Rotate elements",
        menu: "Mesh/Transform/Rotate",
        shortcut: "",
        params: "by: [number, number, number] (degrees about the world's X, then Y, then Z axis, around the middle of the selected vertices, edges or faces)",
        enabled: Session::can_transform_elements,
        undo: Some("Rotate"),
        run: |s, p| {
            let turn = euler(vec3_param(p, "by")?.ok_or("needs \"by\": how far to turn, as [x, y, z] in degrees")?);
            s.transform_elements(|frame| {
                let centre = frame.transform_point3(Vec3::ZERO);
                Mat4::from_translation(centre) * Mat4::from_quat(turn) * Mat4::from_translation(-centre)
            })
        },
    },
    CommandSpec {
        id: "mesh.scale",
        label: "Scale elements",
        menu: "Mesh/Transform/Scale",
        shortcut: "",
        params: "by: number or [number, number, number] (a factor on the object's own axes, around the middle of the selected vertices, edges or faces; not 0)",
        enabled: Session::can_transform_elements,
        undo: Some("Scale"),
        run: |s, p| {
            let by = scale_param(p, "selection")?;
            s.transform_elements(|frame| frame * Mat4::from_scale(by) * frame.inverse())
        },
    },
    CommandSpec {
        id: "mesh.extrude",
        label: "Extrude",
        menu: "Mesh/Extrude",
        shortcut: "",
        params: "distance: number (metres out along the way the selected faces face in the world; negative goes in; default: as far as their edges are long on average)",
        enabled: Session::can_change_faces,
        undo: Some("Extrude"),
        run: |s, p| {
            let distance = match p.get("distance") {
                None => None,
                Some(v) => Some(v.as_f64().filter(|n| n.is_finite()).ok_or("distance must be a number")? as f32),
            };
            s.extrude(distance)
        },
    },
    CommandSpec {
        id: "mesh.inset",
        label: "Inset",
        menu: "Mesh/Inset",
        shortcut: "",
        params: "thickness: number (metres, the width of the rim inside the selected faces' outline; default: a quarter of their edges' average length)",
        enabled: Session::can_change_faces,
        undo: Some("Inset"),
        run: |s, p| {
            let thickness = match p.get("thickness") {
                None => None,
                Some(v) => Some(v.as_f64().filter(|n| n.is_finite()).ok_or("thickness must be a number")? as f32),
            };
            s.inset(thickness)
        },
    },
    CommandSpec {
        id: "mesh.loopCut",
        label: "Loop Cut",
        menu: "Mesh/Loop Cut",
        shortcut: "",
        params: "cuts: integer (how many evenly spaced cuts to make across the ring of four-sided faces the one selected edge crosses, 1 to 64; default 1)",
        enabled: |s| s.can_loop_cut().map(|_| ()),
        undo: Some("Loop Cut"),
        run: |s, p| {
            let cuts = match p.get("cuts") {
                None => 1,
                Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("cuts must be a whole number from 1 to 64")?,
            };
            s.loop_cut(cuts)
        },
    },
    CommandSpec {
        id: "mesh.bevel",
        label: "Bevel",
        menu: "Mesh/Bevel",
        shortcut: "",
        params: "width: number (metres along the neighbouring edges, how far each new face cuts into the faces beside the bevelled edge; default: a tenth of the bevelled edges' average length)",
        enabled: Session::can_bevel,
        undo: Some("Bevel"),
        run: |s, p| {
            let width = match p.get("width") {
                None => None,
                Some(v) => Some(v.as_f64().filter(|n| n.is_finite()).ok_or("width must be a number")? as f32),
            };
            s.bevel(width)
        },
    },
    CommandSpec {
        id: "mesh.mergeAtCentre",
        label: "Merge at Centre",
        menu: "Mesh/Merge/At Centre",
        shortcut: "",
        params: "none (merges every vertex the selection covers into one at their centre; faces that close up go)",
        enabled: Session::can_merge_at_centre,
        undo: Some("Merge"),
        run: |s, _| s.merge_at_centre(),
    },
    CommandSpec {
        id: "mesh.mergeByDistance",
        label: "Merge by Distance",
        menu: "Mesh/Merge/By Distance",
        shortcut: "",
        params: "distance: number (metres in the world; vertices this close, or joined by a chain of vertices this close, become one at their centre; default 0.001). Works on the selected vertices, or every vertex when nothing is selected",
        enabled: Session::can_merge_by_distance,
        undo: Some("Merge by Distance"),
        run: |s, p| {
            let distance = match p.get("distance") {
                None => 0.001,
                Some(v) => v.as_f64().filter(|n| n.is_finite() && *n > 0.0).ok_or("distance must be a positive number")? as f32,
            };
            s.merge_by_distance(distance)
        },
    },
    CommandSpec {
        id: "mesh.bridge",
        label: "Bridge",
        menu: "Mesh/Bridge",
        shortcut: "",
        params: "none (joins the two runs of border edges the selection covers with a band of faces; selected faces are taken out first and their outlines joined)",
        enabled: Session::can_bridge,
        undo: Some("Bridge"),
        run: |s, _| s.bridge(),
    },
    CommandSpec {
        id: "mesh.markSeam",
        label: "Mark Seam",
        menu: "UV/Mark Seam",
        shortcut: "",
        params: "none (marks the edges the selection covers as UV seams, where an unwrap cuts the surface open; answers how many changed as changed)",
        enabled: Session::can_mark_seams,
        undo: Some("Mark Seam"),
        run: |s, _| s.mark_seams(true),
    },
    CommandSpec {
        id: "mesh.clearSeam",
        label: "Clear Seam",
        menu: "UV/Clear Seam",
        shortcut: "",
        params: "none (clears the seam mark from the edges the selection covers; answers how many changed as changed)",
        enabled: Session::can_mark_seams,
        undo: Some("Clear Seam"),
        run: |s, _| s.mark_seams(false),
    },
    CommandSpec {
        id: "mesh.unwrap",
        label: "Unwrap",
        menu: "UV/Unwrap",
        shortcut: "",
        params: "margin: number (the gap between pieces as a share of the texture's side, 0 to 0.25, about; default 0.02). Lays every face of the mesh out on the texture square, cut open along the seams, keeping each face's angles as near as it can and each piece at its size against the others; answers how many pieces it made as charts and how many close up with no seam to open them as closed, which come out folded over",
        enabled: Session::can_unwrap,
        undo: Some("Unwrap"),
        run: |s, p| {
            let margin = match p.get("margin") {
                None => 0.02,
                Some(v) => v.as_f64().filter(|n| n.is_finite()).ok_or("margin must be a number")? as f32,
            };
            s.unwrap(margin)
        },
    },
    CommandSpec {
        id: "mesh.knife",
        label: "Knife",
        menu: "Mesh/Knife",
        shortcut: "",
        params: "from: [x, y] and to: [x, y] (pixels from the view's top left corner, the ends of the straight line to cut along; cuts the selected faces, or every face turned toward the view when no face is selected)",
        enabled: |s| {
            s.editing()?;
            has_view(s)
        },
        undo: Some("Knife"),
        run: |s, p| {
            let point = |k: &str| -> Result<Vec2, String> {
                let pair = p.get(k).and_then(Value::as_array).filter(|a| a.len() == 2);
                let number = |i: usize| pair.and_then(|a| a.get(i)).and_then(Value::as_f64).filter(|n| n.is_finite()).map(|n| n as f32);
                match (number(0), number(1)) {
                    (Some(x), Some(y)) => Ok(Vec2::new(x, y)),
                    _ => Err(format!("needs \"{k}\" as [x, y] in pixels")),
                }
            };
            let (from, to) = (point("from")?, point("to")?);
            let (camera, width, height) = s.active_view()?.with(|v| v.lens());
            s.knife(&camera, width, height, from, to)
        },
    },
    CommandSpec {
        id: "object.move",
        label: "Move",
        menu: "Object/Transform/Move",
        shortcut: "",
        params: "by: [number, number, number] (metres, along the world's axes); ids: array of integer (optional, the selection)",
        enabled: always,
        undo: Some("Move"),
        run: |s, p| {
            let by = vec3_param(p, "by")?.ok_or("needs \"by\": how far to move, as [x, y, z]")?;
            for id in outermost(s, &targets(s, p)?) {
                let parent = parent_matrix(s, id)?;
                let mut t = transform_of(s, id)?;
                t.translation += parent.inverse().transform_vector3(by);
                set(s, id, t)?;
            }
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "object.rotate",
        label: "Rotate",
        menu: "Object/Transform/Rotate",
        shortcut: "",
        params: "by: [number, number, number] (degrees about the world's X, then Y, then Z axis, around each object's own origin); ids: array of integer (optional, the selection)",
        enabled: always,
        undo: Some("Rotate"),
        run: |s, p| {
            let by = vec3_param(p, "by")?.ok_or("needs \"by\": how far to turn, as [x, y, z] in degrees")?;
            let turn = euler(by);
            for id in outermost(s, &targets(s, p)?) {
                let parent = parent_matrix(s, id)?;
                let world = s.scene.world_matrix(id).ok_or_else(|| format!("there is no object {}", id.get()))?;
                let origin = world.transform_point3(Vec3::ZERO);
                let turned = Mat4::from_translation(origin) * Mat4::from_quat(turn) * Mat4::from_translation(-origin) * world;
                let mut t = transform_of(s, id)?;
                t.rotation = decompose(parent.inverse() * turned)?.rotation;
                set(s, id, t)?;
            }
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "object.scale",
        label: "Scale",
        menu: "Object/Transform/Scale",
        shortcut: "",
        params: "by: number or [number, number, number] (a factor on each object's own axes; not 0); ids: array of integer (optional, the selection)",
        enabled: always,
        undo: Some("Scale"),
        run: |s, p| {
            let by = scale_param(p, "object")?;
            for id in outermost(s, &targets(s, p)?) {
                let mut t = transform_of(s, id)?;
                t.scale *= by;
                set(s, id, t)?;
            }
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "object.setTransform",
        label: "Set transform",
        menu: "Object/Transform/Set",
        shortcut: "",
        params: "id: integer; translation: [number, number, number] (optional); rotation: [number, number, number] (degrees about X, then Y, then Z; optional); scale: [number, number, number] (optional); all relative to the parent",
        enabled: always,
        undo: Some("Set transform"),
        run: |s, p| {
            let id = id_param(p)?;
            let mut t = transform_of(s, id)?;
            let (translation, rotation, scale) = (vec3_param(p, "translation")?, vec3_param(p, "rotation")?, vec3_param(p, "scale")?);
            if translation.is_none() && rotation.is_none() && scale.is_none() {
                return Err("needs a \"translation\", \"rotation\" or \"scale\" to set".to_owned());
            }
            if scale.is_some_and(|v| v.x == 0.0 || v.y == 0.0 || v.z == 0.0) {
                return Err("a scale of 0 would flatten the object for good; use a small number instead".to_owned());
            }
            t.translation = translation.unwrap_or(t.translation);
            t.rotation = rotation.map_or(t.rotation, euler);
            t.scale = scale.unwrap_or(t.scale);
            set(s, id, t)?;
            Ok(transform_json(&t))
        },
    },
    CommandSpec {
        id: "object.rename",
        label: "Rename",
        menu: "Object/Rename",
        shortcut: "F2",
        params: "id: integer; name: string",
        enabled: always,
        undo: Some("Rename"),
        run: |s, p| {
            let id = id_param(p)?;
            let name = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or("needs a \"name\" that isn't blank")?;
            s.scene.rename(id, name).map_err(|e| e.to_string())?;
            Ok(json!({"name": name}))
        },
    },
    CommandSpec {
        id: "object.parent",
        label: "Parent",
        menu: "Object/Parent",
        shortcut: "",
        params: "id: integer; parent: integer or null (null moves it to the top of the scene); keep: boolean (optional, true: it stays where it is in the world)",
        enabled: always,
        undo: Some("Parent"),
        run: |s, p| {
            let id = id_param(p)?;
            let parent = match p.get("parent") {
                Some(Value::Null) => None,
                Some(v) => Some(v.as_u64().map(Id::from_raw).ok_or("parent must be an object id or null")?),
                None => return Err("needs a \"parent\": an object id, or null for the top of the scene".to_owned()),
            };
            let world = s.scene.world_matrix(id).ok_or_else(|| format!("there is no object {}", id.get()))?;
            s.scene.set_parent(id, parent).map_err(|e| e.to_string())?;
            if p.get("keep").and_then(Value::as_bool).unwrap_or(true) {
                let t = decompose(parent_matrix(s, id)?.inverse() * world)?;
                set(s, id, t)?;
            }
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "view.pick",
        label: "Pick in the view",
        menu: "Select/Pick in the view",
        shortcut: "",
        params: "x: number (pixels from the view's left edge); y: number (pixels from its top edge); extend: boolean (optional, false: adds to the selection, or takes the active object out of it)",
        enabled: has_view,
        undo: None,
        run: |s, p| {
            let coordinate = |k: &str| {
                p.get(k).and_then(Value::as_f64).filter(|n| n.is_finite()).map(|n| n as f32).ok_or_else(|| format!("needs \"{k}\" in pixels"))
            };
            let (x, y) = (coordinate("x")?, coordinate("y")?);
            let extend = p.get("extend").and_then(Value::as_bool).unwrap_or(false);
            if s.mode == Mode::Edit {
                let Some((element, mesh)) = s.active_view()?.with(|v| v.pick_element_at(x, y)) else {
                    return Err("the view isn't showing the mesh being edited yet".to_owned());
                };
                s.apply_element_pick(element, mesh, extend);
                let mut out = s.edit_json();
                if let Some(map) = out.as_object_mut() {
                    map.insert("picked".to_owned(), json!(element.map(|e| e.number())));
                }
                return Ok(out);
            }
            let picked = s.active_view()?.with(|v| v.pick_at(x, y));
            s.apply_pick(picked, extend);
            let mut out = s.selection_json();
            if let Some(map) = out.as_object_mut() {
                map.insert("picked".to_owned(), json!(picked));
            }
            Ok(out)
        },
    },
    CommandSpec {
        id: "view.tool",
        label: "Tool",
        menu: "Object/Tool",
        shortcut: "",
        params: "tool: \"select\", \"move\", \"rotate\", \"scale\" or \"knife\" (with move, rotate or scale, the active object shows handles to drag; with knife, a drag in Edit mode draws a line to cut the faces along)",
        enabled: has_view,
        undo: None,
        run: |s, p| {
            let name = p.get("tool").and_then(Value::as_str).ok_or("needs a \"tool\": select, move, rotate, scale or knife")?;
            let tool = Tool::parse(name).ok_or_else(|| format!("there is no tool {name}; the tools are select, move, rotate, scale and knife"))?;
            s.active_view()?.with(|v| v.set_tool(tool));
            Ok(json!({"tool": tool.name()}))
        },
    },
    CommandSpec {
        id: "view.shading",
        label: "Shading",
        menu: "View/Shading",
        shortcut: "",
        params: "shading: \"solid\", \"wireframe\", \"edges\" (solid faces with their edges) or \"xray\" (see-through faces with their edges)",
        enabled: has_view,
        undo: None,
        run: |s, p| {
            let name = p.get("shading").and_then(Value::as_str).ok_or("needs a \"shading\": solid, wireframe, edges or xray")?;
            let shading =
                Shading::parse(name).ok_or_else(|| format!("there is no shading {name}; the shadings are solid, wireframe, edges and xray"))?;
            s.active_view()?.with(|v| v.set_shading(shading));
            Ok(json!({"shading": shading.name()}))
        },
    },
    CommandSpec {
        id: "view.frameAll",
        label: "Frame all",
        menu: "View/Frame all",
        shortcut: "Home",
        params: "",
        enabled: has_view,
        undo: None,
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
        undo: None,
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
        undo: None,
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
        undo: None,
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
        undo: None,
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
        undo: None,
        run: |s, _| {
            s.active_view()?.with(|v| v.clear_strokes());
            Ok(json!({}))
        },
    },
    CommandSpec {
        id: "modifier.add",
        label: "Add modifier",
        menu: "Object/Modifiers/Add",
        shortcut: "",
        params: "type: \"mirror\", \"array\", \"subdivision\", \"solidify\" or \"boolean\"; settings: object (optional, as modifier.set takes them); id: integer (optional, the active object). Adds it at the bottom of the object's stack",
        enabled: Session::can_add_modifier,
        undo: Some("Add modifier"),
        run: |s, p| s.add_modifier(p),
    },
    CommandSpec {
        id: "modifier.set",
        label: "Change modifier",
        menu: "Object/Modifiers/Change",
        shortcut: "",
        params: "index: integer (from 0 at the top); settings: object, any of name: string, enabled: boolean, for mirror axes: [boolean, boolean, boolean] (the planes across X, Y and Z), merge: boolean (join the halves where they meet), distance: number (how near the plane a vertex joins, in the object's units); for array count: integer (1 to 1000 pieces, the original included), relative: [x, y, z] (the shift between copies as a share of the mesh's size), constant: [x, y, z] (a further shift, in the object's units), merge: boolean (join vertices of neighbouring copies that meet), distance: number (how near they have to be); for subdivision level: integer (0 to 6, how many times the mesh is smoothed); for solidify thickness: number (in the object's units), offset: number (-1 grows the shell inward from the surface, 1 outward, 0 both ways), rim: boolean (close open edges with a rim); for boolean operation: \"difference\" (cut the object out), \"union\" (join it) or \"intersect\" (keep only what both fill), object: integer (the other mesh's id; the mesh follows it as it moves or changes, and stays as it is when there is none or it is deleted); id: integer (optional, the active object)",
        enabled: Session::can_change_modifier,
        undo: Some("Change modifier"),
        run: |s, p| s.set_modifier(p),
    },
    CommandSpec {
        id: "modifier.move",
        label: "Move modifier",
        menu: "Object/Modifiers/Move",
        shortcut: "",
        params: "index: integer (from 0 at the top); to: integer (the place it moves to); id: integer (optional, the active object)",
        enabled: Session::can_change_modifier,
        undo: Some("Move modifier"),
        run: |s, p| s.move_modifier(p),
    },
    CommandSpec {
        id: "modifier.apply",
        label: "Apply modifier",
        menu: "Object/Modifiers/Apply",
        shortcut: "",
        params: "index: integer (optional, 0: only the top modifier applies); id: integer (optional, the active object). Makes its result the object's own polygons and takes it out of the stack",
        enabled: Session::can_change_modifier,
        undo: Some("Apply modifier"),
        run: |s, p| s.apply_modifier(p),
    },
    CommandSpec {
        id: "modifier.remove",
        label: "Remove modifier",
        menu: "Object/Modifiers/Remove",
        shortcut: "",
        params: "index: integer (from 0 at the top); id: integer (optional, the active object)",
        enabled: Session::can_change_modifier,
        undo: Some("Remove modifier"),
        run: |s, p| s.remove_modifier(p),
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
