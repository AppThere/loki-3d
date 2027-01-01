//! Files: Loki 3D's own project format, glTF and USD read and write, and FBX, OBJ and Alembic import.
//!
//! So far only glTF, through craft-libs' craft-mesh ([`gltf`]): phase 0 of the plan checks that a file goes in and
//! comes back out. USD (through openusd), the project format and the import-only formats come in phase 1.
//!
//! A file holds more than a Loki 3D scene does yet: materials, UVs, skins, morph targets and animations have no place
//! in it until their phases. So a read answers two things: the objects the scene can hold ([`Imported::objects`]),
//! and the file itself ([`Carried`]), which a write starts from. What the scene changed (names, transforms, parents,
//! objects deleted or added) goes into the written file; everything else in it comes back as it was read.

pub mod gltf;

use l3d_core::Transform;
use l3d_mesh::TriMesh;

/// An object read from a file, for the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedObject {
    pub name: String,
    /// Its parent, as an index into [`Imported::objects`]; parents come before their children.
    pub parent: Option<usize>,
    pub transform: Transform,
    /// Its geometry, triangulated for drawing; `None` for a node that places nothing.
    pub mesh: Option<TriMesh>,
    /// Which of the file's objects this is, so a write can find what the scene doesn't hold.
    pub source: Source,
}

/// Where an object came from in the file it was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Source(usize);

/// What a file read answers.
#[derive(Clone, Debug)]
pub struct Imported {
    pub objects: Vec<ImportedObject>,
    pub carried: Carried,
    /// What the reader left out or repaired, in words a person can read.
    pub warnings: Vec<String>,
}

/// The file as it was read, kept so a write can give back what Loki 3D doesn't model yet.
#[derive(Clone, Debug, Default)]
pub struct Carried {
    scene: craft_mesh::Scene,
}

/// An object to write: one that came from the file, or one made in Loki 3D.
#[derive(Clone, Debug)]
pub struct ExportObject<'a> {
    pub name: &'a str,
    /// Its parent, as an index into the list being written; parents come before their children.
    pub parent: Option<usize>,
    pub transform: Transform,
    pub content: Content<'a>,
}

/// What an object being written holds.
#[derive(Clone, Copy, Debug)]
pub enum Content<'a> {
    /// Nothing: an empty.
    Empty,
    /// The file's own object: its mesh, skin and everything else come back as they were read.
    Source(Source),
    /// A mesh made in Loki 3D.
    Mesh(&'a TriMesh),
}
