//! Files: Loki 3D's own project format, glTF and USD read and write, and FBX, OBJ and Alembic import.
//!
//! So far Loki 3D's own project format ([`project`]), glTF through craft-libs' craft-mesh ([`gltf`]), and USD through
//! openusd ([`usd`]). The import-only formats come later in phase 1.
//!
//! A file holds more than a Loki 3D scene does yet: materials, UVs, skins, morph targets and animations have no place
//! in it until their phases. So a read answers two things: the objects the scene can hold ([`Imported::objects`]),
//! and the file itself ([`Carried`]), which a write in the same format starts from. What the scene changed (names,
//! transforms, parents, objects deleted or added) goes into the written file; everything else in it comes back as it
//! was read. Written in the other format, the objects keep only what the scene holds.

pub mod gltf;
pub mod project;
pub mod usd;

use std::sync::Arc;

use glam::Vec3;
use l3d_core::Transform;
use l3d_mesh::TriMesh;

/// An object read from a file, for the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedObject {
    pub name: String,
    /// Its parent, as an index into [`Imported::objects`]; parents come before their children.
    pub parent: Option<usize>,
    pub transform: Transform,
    /// Its geometry, triangulated for drawing; `None` for an object that places nothing.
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

/// The file as it was read, kept so a write can give back what Loki 3D doesn't model yet. It keeps the file's bytes
/// too, so that a project file can carry it and read it back the same way.
#[derive(Clone, Debug, Default)]
pub struct Carried {
    file: File,
    original: Option<Arc<[u8]>>,
}

impl Carried {
    fn new(file: File, bytes: &[u8]) -> Self {
        Self { file, original: Some(Arc::from(bytes)) }
    }

    /// The format and bytes of the file as it was read, or `None` when the document wasn't opened from one.
    pub fn original(&self) -> Option<(&'static str, &[u8])> {
        let kind = match self.file {
            File::None => return None,
            File::Gltf(_) => "gltf",
            File::Usd(_) => "usd",
        };
        Some((kind, self.original.as_deref()?))
    }

    /// Whether the file has an object for this source, as a project file read back names it.
    fn holds(&self, source: Source) -> bool {
        match &self.file {
            File::None => false,
            File::Gltf(scene) => source.0 < scene.nodes.len(),
            File::Usd(file) => source.0 < file.prims.len(),
        }
    }
}

#[derive(Clone, Debug, Default)]
enum File {
    #[default]
    None,
    Gltf(Box<craft_mesh::Scene>),
    Usd(Box<usd::UsdFile>),
}

/// An object to write: one that came from the file, one made in Loki 3D, or both at once when the file is written
/// in another format than it was read in.
#[derive(Clone, Copy, Debug)]
pub struct ExportObject<'a> {
    pub name: &'a str,
    /// Its parent, as an index into the list being written; parents come before their children.
    pub parent: Option<usize>,
    pub transform: Transform,
    /// The file's own object, whose mesh, materials, skin and the rest come back as they were read when the file is
    /// written in the format it was read in.
    pub source: Option<Source>,
    /// The mesh the scene draws, written when the object has no source in the format being written.
    pub mesh: Option<&'a TriMesh>,
}

/// One normal per vertex, averaged from the faces around it and weighted by their areas.
fn smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut sum = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| i as usize);
        if let (Some(pa), Some(pb), Some(pc)) = (positions.get(a), positions.get(b), positions.get(c)) {
            let n = (*pb - *pa).cross(*pc - *pa);
            for v in [a, b, c] {
                if let Some(s) = sum.get_mut(v) {
                    *s += n;
                }
            }
        }
    }
    sum.into_iter().map(|n| n.try_normalize().unwrap_or(Vec3::Y)).collect()
}

/// A mesh that draws nothing is no mesh: `None` when it has no points or no whole triangle.
fn tri_mesh(positions: Vec<Vec3>, normals: Option<Vec<Vec3>>, indices: Vec<u32>) -> Option<TriMesh> {
    if positions.is_empty() || indices.len() < 3 {
        return None;
    }
    let normals = match normals {
        Some(n) if n.len() == positions.len() => n.into_iter().map(|n| n.try_normalize().unwrap_or(Vec3::Y)).collect(),
        _ => smooth_normals(&positions, &indices),
    };
    Some(TriMesh { positions, normals, indices })
}
