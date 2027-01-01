//! Loki 3D's core: ids, math, units and the scene graph that every other crate builds on.
//!
//! Conventions, the same as glTF's and Godot's so that export needs no conversion: the Y axis points up, one unit is
//! one metre, and rotations are unit quaternions.

pub use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};

mod scene;

pub use scene::{Object, ObjectKind, Scene, SceneError};

/// The length one scene unit stands for. Loki 3D works in metres, as glTF and USD's `metersPerUnit = 1` do.
pub const METRES_PER_UNIT: f32 = 1.0;

/// The axis that points up in every scene.
pub const UP: Vec3 = Vec3::Y;

/// A stable identity for anything in a document (an object today; meshes, materials, bones and actions later).
/// Ids are never reused within a document, so an undo step or a file can name a thing that was deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Id {
    /// The id's number, for files and the command interface.
    pub fn get(self) -> u64 {
        self.0
    }

    /// The id with this number, as read back from a file or a command's arguments.
    pub fn from_raw(n: u64) -> Self {
        Self(n)
    }
}

/// Hands out a document's ids in order.
#[derive(Clone, Debug, Default)]
pub struct IdGen {
    next: u64,
}

impl IdGen {
    /// The next unused id.
    pub fn next_id(&mut self) -> Id {
        self.next += 1;
        Id(self.next)
    }

    /// The highest id handed out so far, or 0 for none.
    pub fn last(&self) -> u64 {
        self.next
    }

    /// Makes sure no id up to `id` is handed out again, after a document with ids of its own is read in.
    pub fn reserve(&mut self, id: Id) {
        self.next = self.next.max(id.0);
    }
}

/// Where something sits relative to its parent: moved, then turned, then scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform {
    /// Where the parent is, the same way round and the same size.
    pub const IDENTITY: Self = Self { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE };

    /// The transform as a matrix that takes the object's local points to its parent's space.
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests;
