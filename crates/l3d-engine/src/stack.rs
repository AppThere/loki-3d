//! Each mesh object's modifier stack: the `modifier.*` commands, and running the stack to make what the views draw.

use std::sync::Arc;

use l3d_core::Id;
use l3d_mesh::EditMesh;
use l3d_modifiers::{MAX_MODIFIERS, Modifier};
use serde_json::{Value, json};

use crate::Session;

impl Session {
    /// Runs object `id`'s stack over its polygons and keeps the result as what the views draw and the exports write.
    /// An object without a stack draws its polygons as they are. When the stack can't run, nothing changes and the
    /// reason comes back.
    pub(crate) fn run_stack(&mut self, id: Id) -> Result<(), String> {
        let polygons = self.polygons.get(&id).ok_or("only a mesh object made as polygons has modifiers")?;
        let triangles = match self.modifiers.get(&id).filter(|s| !s.is_empty()) {
            Some(stack) => l3d_modifiers::evaluate(polygons, stack)?.to_tri_mesh().0,
            None => polygons.to_tri_mesh().0,
        };
        self.meshes.insert(id, Arc::new(triangles));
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
        let kind =
            params.get("type").and_then(Value::as_str).ok_or("needs the \"type\" of modifier to add: mirror, array, subdivision or solidify")?;
        let mut modifier = Modifier::new(kind)?;
        if let Some(settings) = params.get("settings") {
            modifier.set(settings)?;
        }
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
        let applied = top.apply(polygons)?;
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
