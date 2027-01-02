//! The modifier stack: what each modifier is, how it reads and writes as JSON, and how the stack runs.

use glam::Vec3;
use l3d_mesh::EditMesh;
use serde_json::{Map, Value, json};

/// The most modifiers one object's stack holds.
pub const MAX_MODIFIERS: usize = 64;

/// One entry of a stack: a modifier with its settings, the name it shows under and whether it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Modifier {
    pub name: String,
    /// A modifier that is off stays in the stack with its settings and changes nothing.
    pub enabled: bool,
    pub kind: ModifierKind,
}

/// What a modifier does, with its settings.
#[derive(Clone, Debug, PartialEq)]
pub enum ModifierKind {
    Mirror(Mirror),
}

/// Mirror: adds a copy of the mesh reflected across each chosen plane through the object's own origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mirror {
    /// Which planes to reflect across: the one at right angles to X, to Y and to Z, in that order. Two or three make
    /// a copy for every combination, four or eight pieces in all.
    pub axes: [bool; 3],
    /// Whether vertices within `distance` of a plane are put on it and shared by both halves, so the halves join.
    pub merge: bool,
    /// How near a plane, in the object's own units, a vertex has to be to be shared when `merge` is on.
    pub distance: f32,
}

impl Default for Mirror {
    fn default() -> Self {
        Self { axes: [true, false, false], merge: true, distance: 0.001 }
    }
}

impl Modifier {
    /// A new modifier of the type `kind` names (`mirror`), with its usual settings.
    pub fn new(kind: &str) -> Result<Self, String> {
        let kind = match kind {
            "mirror" => ModifierKind::Mirror(Mirror::default()),
            other => return Err(format!("there is no {other:?} modifier; the modifiers so far: mirror")),
        };
        let name = match kind {
            ModifierKind::Mirror(_) => "Mirror",
        };
        Ok(Self { name: name.to_owned(), enabled: true, kind })
    }

    /// The name the command interface and files use for the type.
    pub fn type_name(&self) -> &'static str {
        match self.kind {
            ModifierKind::Mirror(_) => "mirror",
        }
    }

    /// The modifier as the command interface and project files write it: `{"type", "name", "enabled", …settings}`.
    pub fn to_json(&self) -> Value {
        let mut out = json!({"type": self.type_name(), "name": self.name, "enabled": self.enabled});
        if let (Some(fields), ModifierKind::Mirror(m)) = (out.as_object_mut(), &self.kind) {
            fields.insert("axes".to_owned(), json!(m.axes));
            fields.insert("merge".to_owned(), json!(m.merge));
            fields.insert("distance".to_owned(), json!(m.distance));
        }
        out
    }

    /// A modifier read back from [`Modifier::to_json`]; settings it leaves out keep their usual values.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let kind = value.get("type").and_then(Value::as_str).ok_or("a modifier needs a \"type\"")?;
        let mut out = Self::new(kind)?;
        let mut rest = value.as_object().cloned().unwrap_or_default();
        rest.remove("type");
        out.set(&Value::Object(rest))?;
        Ok(out)
    }

    /// Changes the settings `changes` names, as `{"name", "enabled", …settings}`, all or none: a bad value or a
    /// setting this type doesn't have is refused and the modifier is left as it was.
    pub fn set(&mut self, changes: &Value) -> Result<(), String> {
        let empty = Map::new();
        let changes = match changes {
            Value::Object(fields) => fields,
            Value::Null => &empty,
            _ => return Err("a modifier's settings come as an object".to_owned()),
        };
        let mut next = self.clone();
        for (key, value) in changes {
            match (key.as_str(), &mut next.kind) {
                ("name", _) => {
                    let name = value.as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or("a modifier's name must be some text")?;
                    next.name = name.chars().take(64).collect();
                }
                ("enabled", _) => next.enabled = value.as_bool().ok_or("enabled must be true or false")?,
                ("axes", ModifierKind::Mirror(m)) => {
                    let axes = value.as_array().filter(|a| a.len() == 3).ok_or("axes must be three trues or falses, for X, Y and Z")?;
                    for (slot, v) in m.axes.iter_mut().zip(axes) {
                        *slot = v.as_bool().ok_or("axes must be three trues or falses, for X, Y and Z")?;
                    }
                }
                ("merge", ModifierKind::Mirror(m)) => m.merge = value.as_bool().ok_or("merge must be true or false")?,
                ("distance", ModifierKind::Mirror(m)) => {
                    m.distance =
                        value.as_f64().filter(|d| d.is_finite() && *d >= 0.0 && *d <= 1e6).ok_or("distance must be a number from 0 up")? as f32;
                }
                ("type", _) => return Err("a modifier's type can't change; remove it and add another".to_owned()),
                (other, _) => return Err(format!("a {} modifier has no setting {other:?}", self.type_name())),
            }
        }
        *self = next;
        Ok(())
    }

    /// Runs this one modifier over `mesh`.
    pub fn apply(&self, mesh: &EditMesh) -> Result<EditMesh, String> {
        match &self.kind {
            ModifierKind::Mirror(m) => mirror(mesh, m),
        }
    }
}

/// Runs the stack over `base` from the first modifier to the last, skipping those that are off, and answers the
/// result. `base` itself is left alone.
pub fn evaluate(base: &EditMesh, stack: &[Modifier]) -> Result<EditMesh, String> {
    let mut mesh = base.clone();
    for m in stack.iter().filter(|m| m.enabled) {
        mesh = m.apply(&mesh).map_err(|e| format!("the {} modifier {:?} couldn't run: {e}", m.type_name(), m.name))?;
    }
    Ok(mesh)
}

/// The mesh with a reflected copy across each plane `settings` chooses. The copy's faces run the other way round,
/// so they face out on their side too. With `merge` on, vertices near a plane are put on it and both halves share
/// them, and a face lying in the plane isn't doubled. Edges that belong to no face are left out of the result.
pub fn mirror(mesh: &EditMesh, settings: &Mirror) -> Result<EditMesh, String> {
    let (mut points, mut faces) = mesh.to_polygons();
    for axis in (0..3).filter(|a| settings.axes[*a]) {
        let near = |p: Vec3| settings.merge && p[axis].abs() <= settings.distance;
        let count = points.len();
        let mut twin = Vec::with_capacity(count);
        for i in 0..count {
            let mut p = points[i];
            if near(p) {
                p[axis] = 0.0;
                points[i] = p;
                twin.push(i as u32);
            } else {
                p[axis] = -p[axis];
                twin.push(u32::try_from(points.len()).map_err(|_| "the mirrored mesh has too many points")?);
                points.push(p);
            }
        }
        let mut copies = Vec::with_capacity(faces.len());
        for face in &faces {
            let copy: Vec<u32> = face.iter().rev().filter_map(|&i| twin.get(i as usize).copied()).collect();
            if copy.len() == face.len() && !copy.iter().all(|i| face.contains(i)) {
                copies.push(copy);
            }
        }
        faces.extend(copies);
    }
    EditMesh::from_polygons(&points, &faces)
}
