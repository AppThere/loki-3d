//! The scene graph: the objects of a document and which one each is parented to.

use std::collections::HashSet;

use crate::{Id, IdGen, Mat4, Transform};

/// What an object is. Empties and meshes exist so far; cameras, lights and armatures come with their crates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    /// A point in space that carries a transform and children, and draws nothing.
    Empty,
    /// A triangle mesh. The engine keeps its geometry beside the scene, keyed by the object's id.
    Mesh,
}

impl ObjectKind {
    /// The name the command interface and files use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Mesh => "mesh",
        }
    }
}

/// One object of the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub id: Id,
    pub name: String,
    pub kind: ObjectKind,
    pub transform: Transform,
    /// The object this one moves with, or `None` at the top of the scene.
    pub parent: Option<Id>,
}

/// Why the scene refused a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// No object has this id.
    NoSuchObject(Id),
    /// Parenting would make an object its own ancestor.
    Cycle { child: Id, parent: Id },
    /// Another object already has this id.
    IdTaken(Id),
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchObject(id) => write!(f, "there is no object {}", id.get()),
            Self::Cycle { child, parent } => {
                write!(f, "object {} can't be parented to {}, which is already one of its children", child.get(), parent.get())
            }
            Self::IdTaken(id) => write!(f, "there is already an object {}", id.get()),
        }
    }
}

impl std::error::Error for SceneError {}

/// Every object of a document, in the order they were added.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    ids: IdGen,
    objects: Vec<Object>,
}

impl Scene {
    /// An empty scene.
    pub fn new() -> Self {
        Self::default()
    }

    /// The objects, in the order they were added.
    pub fn objects(&self) -> &[Object] {
        &self.objects
    }

    /// The object with this id.
    pub fn get(&self, id: Id) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    fn get_mut(&mut self, id: Id) -> Option<&mut Object> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    /// Adds an object at the top of the scene and answers its new id.
    pub fn add(&mut self, name: impl Into<String>, kind: ObjectKind, transform: Transform) -> Id {
        let id = self.ids.next_id();
        self.objects.push(Object { id, name: name.into(), kind, transform, parent: None });
        id
    }

    /// Adds an object at the top of the scene under an id it had before, as a file read back names it. The id must
    /// be free; no id up to it is handed out afterwards.
    pub fn add_with_id(&mut self, id: Id, name: impl Into<String>, kind: ObjectKind, transform: Transform) -> Result<(), SceneError> {
        if self.get(id).is_some() {
            return Err(SceneError::IdTaken(id));
        }
        self.ids.reserve(id);
        self.objects.push(Object { id, name: name.into(), kind, transform, parent: None });
        Ok(())
    }

    /// The highest id this scene has handed out, or 0 for none: a file keeps it, so that ids of deleted objects aren't
    /// handed out again after the file is read back.
    pub fn last_id(&self) -> u64 {
        self.ids.last()
    }

    /// Makes sure no id up to `id` is handed out, after a file that had handed out ids up to it is read back.
    pub fn reserve_id(&mut self, id: Id) {
        self.ids.reserve(id);
    }

    /// Parents `child` to `parent`, or moves it to the top of the scene with `None`. The child keeps its local
    /// transform, so it moves with its new parent.
    pub fn set_parent(&mut self, child: Id, parent: Option<Id>) -> Result<(), SceneError> {
        if self.get(child).is_none() {
            return Err(SceneError::NoSuchObject(child));
        }
        if let Some(p) = parent {
            if self.get(p).is_none() {
                return Err(SceneError::NoSuchObject(p));
            }
            if p == child || self.ancestors(p).contains(&child) {
                return Err(SceneError::Cycle { child, parent: p });
            }
        }
        if let Some(o) = self.get_mut(child) {
            o.parent = parent;
        }
        Ok(())
    }

    /// Moves, turns or scales an object relative to its parent.
    pub fn set_transform(&mut self, id: Id, transform: Transform) -> Result<(), SceneError> {
        self.get_mut(id).ok_or(SceneError::NoSuchObject(id))?.transform = transform;
        Ok(())
    }

    /// Gives an object a new name.
    pub fn rename(&mut self, id: Id, name: impl Into<String>) -> Result<(), SceneError> {
        self.get_mut(id).ok_or(SceneError::NoSuchObject(id))?.name = name.into();
        Ok(())
    }

    /// Makes sure this scene hands out no id that `other` has handed out, when an older copy of a document takes the
    /// place of a newer one (an undo), so that an id still never names two things.
    pub fn reserve_ids_of(&mut self, other: &Scene) {
        self.ids.reserve(Id(other.ids.last()));
    }

    /// Removes an object. Its children move up to its parent and keep their local transforms.
    pub fn remove(&mut self, id: Id) -> Result<Object, SceneError> {
        let at = self.objects.iter().position(|o| o.id == id).ok_or(SceneError::NoSuchObject(id))?;
        let removed = self.objects.remove(at);
        for o in &mut self.objects {
            if o.parent == Some(id) {
                o.parent = removed.parent;
            }
        }
        Ok(removed)
    }

    /// The object's ancestors, nearest first.
    fn ancestors(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut seen = HashSet::from([id]);
        let mut at = self.get(id).and_then(|o| o.parent);
        // `set_parent` refuses cycles, so the walk ends; `seen` keeps it finite even if a bug ever made one.
        while let Some(p) = at {
            if !seen.insert(p) {
                break;
            }
            out.push(p);
            at = self.get(p).and_then(|o| o.parent);
        }
        out
    }

    /// The matrix that takes the object's local points to world space: its own transform after each ancestor's.
    pub fn world_matrix(&self, id: Id) -> Option<Mat4> {
        let local = self.get(id)?.transform.matrix();
        Some(self.ancestors(id).iter().filter_map(|a| self.get(*a)).fold(local, |m, a| a.transform.matrix() * m))
    }
}
