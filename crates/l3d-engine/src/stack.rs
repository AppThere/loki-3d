//! Each mesh object's modifier stack: the `modifier.*` commands, and running the stack to make what the views draw.

use std::collections::HashSet;
use std::sync::Arc;

use l3d_core::{Id, Mat4, Vec3};
use l3d_mesh::{EditMesh, TriMesh};
use l3d_modifiers::{MAX_MODIFIERS, Modifier, ModifierKind};
use serde_json::{Value, json};

use crate::Session;

/// One object a stack's boolean modifiers used when the stack last ran: its shape, and where it stood in the mesh's
/// own space. When either changes, the stack runs again.
#[derive(Clone, Debug)]
pub(crate) struct BooleanInput {
    object: u64,
    mesh: Option<Arc<TriMesh>>,
    at: Option<Mat4>,
}

impl BooleanInput {
    fn same(&self, other: &Self) -> bool {
        let mesh = match (&self.mesh, &other.mesh) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.object == other.object && mesh && self.at == other.at
    }

    /// The object's triangles placed in the mesh's space, facing out there too.
    fn triangles(&self) -> Option<Vec<[Vec3; 3]>> {
        let (mesh, at) = (self.mesh.as_ref()?, self.at?);
        // A mirroring placement turns the triangles inside out, so their corners go the other way round.
        let flip = at.determinant() < 0.0;
        let point = |i: u32| mesh.positions.get(i as usize).map(|p| at.transform_point3(*p));
        Some(
            mesh.indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter_map(|&[a, b, c]| if flip { Some([point(a)?, point(c)?, point(b)?]) } else { Some([point(a)?, point(b)?, point(c)?]) })
                .collect(),
        )
    }
}

impl Session {
    /// Where object `other` stands in object `id`'s own space, if both are in the scene and `id`'s placement can be
    /// undone (a scale of zero can't).
    fn placed_in(&self, id: Id, other: Id) -> Option<Mat4> {
        let own = self.scene.world_matrix(id)?;
        let det = own.determinant();
        if !det.is_finite() || det.abs() <= f32::MIN_POSITIVE {
            return None;
        }
        Some(own.inverse() * self.scene.world_matrix(other)?)
    }

    /// The objects object `id`'s boolean modifiers use, as they stand now.
    fn boolean_inputs_now(&self, id: Id) -> Vec<BooleanInput> {
        let objects = self.modifiers.get(&id).map(|s| l3d_modifiers::operands(s)).unwrap_or_default();
        objects
            .into_iter()
            .map(|object| {
                let other = Id::from_raw(object);
                let usable = other != id;
                BooleanInput {
                    object,
                    mesh: if usable { self.meshes.get(&other).cloned() } else { None },
                    at: if usable { self.placed_in(id, other) } else { None },
                }
            })
            .collect()
    }

    /// Runs again each stack whose boolean modifiers use an object that moved or changed shape since the stack last
    /// ran, the objects they use first, so a mesh follows what cuts it. A stack that can't run now is refused, with
    /// its reason.
    pub(crate) fn refresh_booleans(&mut self) -> Result<(), String> {
        let users: Vec<Id> = self.modifiers.iter().filter(|(_, s)| !l3d_modifiers::operands(s).is_empty()).map(|(id, _)| *id).collect();
        self.boolean_inputs.retain(|id, _| users.contains(id));
        let mut order = Vec::with_capacity(users.len());
        let (mut seen, mut done) = (HashSet::new(), HashSet::new());
        for &start in &users {
            let mut work = vec![(start, false)];
            while let Some((id, finished)) = work.pop() {
                if finished {
                    if done.insert(id) {
                        order.push(id);
                    }
                    continue;
                }
                // Met again before it is finished means the objects use each other; the loop is left where it is.
                if !seen.insert(id) {
                    continue;
                }
                work.push((id, true));
                for object in self.modifiers.get(&id).map(|s| l3d_modifiers::operands(s)).unwrap_or_default() {
                    let other = Id::from_raw(object);
                    if users.contains(&other) && !seen.contains(&other) {
                        work.push((other, false));
                    }
                }
            }
        }
        for id in order {
            let now = self.boolean_inputs_now(id);
            let unchanged = self.boolean_inputs.get(&id).is_some_and(|old| old.len() == now.len() && old.iter().zip(&now).all(|(a, b)| a.same(b)));
            if !unchanged {
                self.run_stack(id)?;
            }
        }
        Ok(())
    }

    /// Whether object `from`'s boolean modifiers use object `target`, directly or through the objects they use.
    fn uses(&self, from: Id, target: Id) -> bool {
        let mut work = vec![from];
        let mut seen = HashSet::new();
        while let Some(id) = work.pop() {
            if id == target {
                return true;
            }
            if seen.insert(id) {
                work.extend(self.modifiers.get(&id).map(|s| l3d_modifiers::operands(s)).unwrap_or_default().into_iter().map(Id::from_raw));
            }
        }
        false
    }

    /// Why object `id`'s `modifier` can't use the object it names, if it can't: the object must be another mesh, and
    /// one that doesn't already use `id` through its own booleans.
    fn check_operand(&self, id: Id, modifier: &Modifier) -> Result<(), String> {
        let ModifierKind::Boolean(l3d_modifiers::Boolean { object: Some(object), .. }) = modifier.kind else { return Ok(()) };
        let other = Id::from_raw(object);
        let Some(found) = self.scene.get(other) else { return Err(format!("there is no object {object}")) };
        if other == id {
            return Err("a mesh can't be cut with itself; pick another object".to_owned());
        }
        if !self.meshes.contains_key(&other) {
            return Err(format!("{} isn't a mesh, so it can't cut or join", found.name));
        }
        if self.uses(other, id) {
            return Err(format!("{} already uses this object through its own boolean, so each would wait on the other", found.name));
        }
        Ok(())
    }

    /// Runs object `id`'s stack over its polygons and keeps the result as what the views draw and the exports write.
    /// An object without a stack draws its polygons as they are. When the stack can't run, nothing changes and the
    /// reason comes back.
    pub(crate) fn run_stack(&mut self, id: Id) -> Result<(), String> {
        let polygons = self.polygons.get(&id).ok_or("only a mesh object made as polygons has modifiers")?;
        let inputs = self.boolean_inputs_now(id);
        let given = |object: u64| inputs.iter().find(|i| i.object == object).and_then(BooleanInput::triangles);
        let triangles = match self.modifiers.get(&id).filter(|s| !s.is_empty()) {
            Some(stack) => l3d_modifiers::evaluate_with(polygons, stack, &given)?.to_tri_mesh().0,
            None => polygons.to_tri_mesh().0,
        };
        self.meshes.insert(id, Arc::new(triangles));
        if inputs.is_empty() {
            self.boolean_inputs.remove(&id);
        } else {
            self.boolean_inputs.insert(id, inputs);
        }
        Ok(())
    }

    /// The object a `modifier.*` command works on: the `id` it names, or the active object, which must be a mesh.
    fn stack_object(&self, params: &Value) -> Result<Id, String> {
        let id = match params.get("id") {
            Some(v) => v.as_u64().map(Id::from_raw).ok_or("id must be an object's id")?,
            None => *self.selection.last().ok_or("select a mesh object to give it modifiers")?,
        };
        if !self.meshes.contains_key(&id) {
            return Err(match self.scene.get(id) {
                Some(o) => format!("{} isn't a mesh, so it has no modifiers", o.name),
                None => format!("there is no object {}", id.get()),
            });
        }
        Ok(id)
    }

    /// Why no modifier can be added now, if it can't: it needs a mesh object selected.
    pub(crate) fn can_add_modifier(&self) -> Result<(), String> {
        self.stack_object(&Value::Null).map(|_| ())
    }

    /// Why an existing modifier can't be changed now, if it can't: the active object needs a stack.
    pub(crate) fn can_change_modifier(&self) -> Result<(), String> {
        let id = self.stack_object(&Value::Null)?;
        if self.modifiers.get(&id).is_none_or(|s| s.is_empty()) { Err("the selected object has no modifiers".to_owned()) } else { Ok(()) }
    }

    /// Which entry of `stack` the `index` parameter names, counted from 0 at the top.
    fn entry(stack: &[Modifier], params: &Value, key: &str) -> Result<usize, String> {
        let index = params.get(key).ok_or_else(|| format!("needs the \"{key}\" of a modifier, counted from 0 at the top"))?;
        let index = index.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| format!("{key} must be a whole number"))?;
        if index >= stack.len() {
            return Err(format!("there is no modifier {index}; the stack has {}", stack.len()));
        }
        Ok(index)
    }

    /// Gives object `id` the stack `stack`, running it first so a stack that can't run is refused with nothing changed.
    fn keep_stack(&mut self, id: Id, stack: Vec<Modifier>) -> Result<Value, String> {
        let made = !self.polygons.contains_key(&id);
        if made {
            // A mesh read as triangles gets polygons, the way Edit mode makes them, so the stack has them to run over.
            let triangles = self.meshes.get(&id).ok_or("only a mesh object has modifiers")?;
            let (polygons, _) = EditMesh::from_tri_mesh_welded(triangles)?;
            self.polygons.insert(id, Arc::new(polygons));
        }
        let old = self.modifiers.insert(id, Arc::new(stack));
        if let Err(why) = self.run_stack(id) {
            match old {
                Some(stack) => self.modifiers.insert(id, stack),
                None => self.modifiers.remove(&id),
            };
            if made {
                self.polygons.remove(&id);
            }
            return Err(why);
        }
        if made {
            // The shape is the engine's own now, not the file's object it was read from.
            self.sources.remove(&id);
        }
        if self.modifiers.get(&id).is_some_and(|s| s.is_empty()) {
            self.modifiers.remove(&id);
        }
        self.settle_edit();
        Ok(self.stack_json(id))
    }

    fn stack_of(&self, id: Id) -> Vec<Modifier> {
        self.modifiers.get(&id).map(|s| s.as_ref().clone()).unwrap_or_default()
    }

    /// `modifier.list`: `{"object", "modifiers": [{"type", "name", "enabled", …settings}]}`, top to bottom, with
    /// what the finished shape draws as.
    pub(crate) fn stack_json(&self, id: Id) -> Value {
        json!({
            "object": id.get(),
            "modifiers": self.stack_of(id).iter().map(Modifier::to_json).collect::<Vec<_>>(),
            "triangles": self.meshes.get(&id).map(|m| m.triangle_count()),
        })
    }

    pub(crate) fn list_modifiers(&self, params: &Value) -> Result<Value, String> {
        Ok(self.stack_json(self.stack_object(params)?))
    }

    /// `modifier.add`: puts a new modifier of `type` at the bottom of the stack, with any settings given.
    pub(crate) fn add_modifier(&mut self, params: &Value) -> Result<Value, String> {
        let id = self.stack_object(params)?;
        let kind = params
            .get("type")
            .and_then(Value::as_str)
            .ok_or("needs the \"type\" of modifier to add: mirror, array, subdivision, solidify or boolean")?;
        let mut modifier = Modifier::new(kind)?;
        if let Some(settings) = params.get("settings") {
            modifier.set(settings)?;
        }
        self.check_operand(id, &modifier)?;
        let mut stack = self.stack_of(id);
        if stack.len() >= MAX_MODIFIERS {
            return Err(format!("an object holds at most {MAX_MODIFIERS} modifiers"));
        }
        stack.push(modifier);
        self.keep_stack(id, stack)
    }

    /// `modifier.set`: changes the settings of the modifier at `index`, all or none.
    pub(crate) fn set_modifier(&mut self, params: &Value) -> Result<Value, String> {
        let id = self.stack_object(params)?;
        let mut stack = self.stack_of(id);
        let index = Self::entry(&stack, params, "index")?;
        let settings = params.get("settings").ok_or("needs the \"settings\" to change, as an object")?;
        stack[index].set(settings)?;
        self.check_operand(id, &stack[index])?;
        self.keep_stack(id, stack)
    }

    /// `modifier.remove`: takes the modifier at `index` out of the stack.
    pub(crate) fn remove_modifier(&mut self, params: &Value) -> Result<Value, String> {
        let id = self.stack_object(params)?;
        let mut stack = self.stack_of(id);
        let index = Self::entry(&stack, params, "index")?;
        stack.remove(index);
        self.keep_stack(id, stack)
    }

    /// `modifier.move`: moves the modifier at `index` to place `to`, so it runs earlier or later.
    pub(crate) fn move_modifier(&mut self, params: &Value) -> Result<Value, String> {
        let id = self.stack_object(params)?;
        let mut stack = self.stack_of(id);
        let index = Self::entry(&stack, params, "index")?;
        let to = Self::entry(&stack, params, "to")?;
        let modifier = stack.remove(index);
        stack.insert(to, modifier);
        self.keep_stack(id, stack)
    }

    /// `modifier.apply`: makes the top modifier's result the object's own polygons and takes it out of the stack, so
    /// the shape stays as it is and the modifier can no longer be changed. Only the top one applies, since the ones
    /// below it ran on its result.
    pub(crate) fn apply_modifier(&mut self, params: &Value) -> Result<Value, String> {
        let id = self.stack_object(params)?;
        let mut stack = self.stack_of(id);
        let index = match params.get("index") {
            None => 0,
            Some(_) => Self::entry(&stack, params, "index")?,
        };
        if stack.is_empty() {
            return Err("the selected object has no modifiers".to_owned());
        }
        if index != 0 {
            return Err("only the top modifier can be applied, since the others run on its result; apply from the top down".to_owned());
        }
        let top = stack.remove(0);
        if !top.enabled {
            return Err(format!("{} is turned off, so applying it would change nothing; turn it on first, or remove it", top.name));
        }
        let polygons = self.polygons.get(&id).ok_or("only a mesh object made as polygons has modifiers")?;
        let inputs = self.boolean_inputs_now(id);
        let given = |object: u64| inputs.iter().find(|i| i.object == object).and_then(BooleanInput::triangles);
        let applied = top.apply_with(polygons, &given)?;
        let old = self.polygons.insert(id, Arc::new(applied));
        let kept = self.keep_stack(id, stack);
        if kept.is_err()
            && let Some(old) = old
        {
            self.polygons.insert(id, old);
        }
        kept
    }
}
