//! glTF 2.0 through craft-mesh: reads `.gltf` and `.glb`, writes `.glb`, Godot's choice of the two.

use std::collections::HashMap;

use craft_mesh::{Corner, Limits, NONE, Node, Part};
use glam::{DMat4, Quat, Vec3};
use l3d_core::Transform;
use l3d_mesh::TriMesh;

use crate::{Carried, Content, ExportObject, Imported, ImportedObject, Source};

fn err(e: craft_mesh::Error) -> String {
    format!("the glTF file couldn't be read: {e}")
}

/// Reads a glTF or GLB file that names no other file (a `.gltf` with its buffers and images embedded, or any `.glb`).
pub fn read(bytes: &[u8]) -> Result<Imported, String> {
    let scene = craft_mesh::gltf::read(bytes, &Limits::default(), &mut craft_mesh::no_external).map_err(err)?;
    let mut objects = Vec::with_capacity(scene.nodes.len());
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut warnings = scene.warnings.clone();
    let meshes: Vec<Option<TriMesh>> = scene.meshes.iter().map(tri_mesh).collect();
    // Parents first: walk down from each root, so an index into `objects` always points back.
    let mut stack: Vec<(usize, Option<usize>)> = scene.roots.iter().rev().map(|&r| (r, None)).collect();
    while let Some((n, parent)) = stack.pop() {
        let Some(node) = scene.nodes.get(n) else { continue };
        if index.contains_key(&n) {
            warnings.push(format!("node {n} is placed twice in the hierarchy; only its first place is kept"));
            continue;
        }
        index.insert(n, objects.len());
        let at = objects.len();
        objects.push(ImportedObject {
            name: if node.name.is_empty() { format!("Node {n}") } else { node.name.clone() },
            parent,
            transform: transform(node),
            mesh: node.mesh.and_then(|m| meshes.get(m).cloned().flatten()),
            source: Source(n),
        });
        stack.extend(node.children.iter().rev().map(|&c| (c, Some(at))));
    }
    Ok(Imported { objects, carried: Carried { scene }, warnings })
}

/// Writes the objects as a GLB file. Objects from `carried` keep their mesh, materials, skin, morph targets and the
/// file's extensions and extras; a skin whose joints were deleted is left out, and named in the warnings. craft-mesh
/// doesn't write animations yet, so a file's animations are not written either, and the warnings say so.
pub fn write(carried: &Carried, objects: &[ExportObject<'_>]) -> Result<(Vec<u8>, Vec<String>), String> {
    let source = &carried.scene;
    let mut warnings = Vec::new();
    let mut out = craft_mesh::Scene {
        materials: source.materials.clone(),
        images: source.images.clone(),
        texture_variants: source.texture_variants.clone(),
        cameras: source.cameras.clone(),
        lights: source.lights.clone(),
        extensions: source.extensions.clone(),
        extras: source.extras.clone(),
        ..Default::default()
    };
    // The file's node each written node came from, to carry its skin and animations across.
    let mut from: HashMap<usize, usize> = HashMap::new();
    let mut meshes: HashMap<usize, usize> = HashMap::new();
    for (i, o) in objects.iter().enumerate() {
        let mut node = Node { name: o.name.to_owned(), transform: matrix(&o.transform), ..Default::default() };
        match o.content {
            Content::Empty => {}
            Content::Mesh(mesh) => {
                out.meshes.push(craft_mesh_of(o.name, mesh));
                node.mesh = Some(out.meshes.len() - 1);
            }
            Content::Source(Source(n)) => {
                let original = source.nodes.get(n).ok_or_else(|| format!("{} isn't one of the file's objects", o.name))?;
                node.camera = original.camera;
                node.light = original.light;
                node.morph_weights = original.morph_weights.clone();
                node.extensions = original.extensions.clone();
                node.extras = original.extras.clone();
                node.skin = original.skin;
                if let Some(m) = original.mesh {
                    let mesh = source.meshes.get(m).ok_or("the file names a mesh it doesn't have")?;
                    let at = *meshes.entry(m).or_insert_with(|| {
                        out.meshes.push(mesh.clone());
                        out.meshes.len() - 1
                    });
                    node.mesh = Some(at);
                }
                from.insert(n, i);
            }
        }
        out.nodes.push(node);
        match o.parent {
            None => out.roots.push(i),
            Some(p) if p < i => {
                if let Some(parent) = out.nodes.get_mut(p) {
                    parent.children.push(i);
                }
            }
            Some(_) => return Err(format!("{} is listed before its parent", o.name)),
        }
    }
    // Skins: each joint moves to its written node. One whose joints are gone can't bend its mesh, so it is left out.
    let mut skins: HashMap<usize, Option<usize>> = HashMap::new();
    for (s, skin) in source.skins.iter().enumerate() {
        let joints: Option<Vec<usize>> = skin.joints.iter().map(|j| from.get(j).copied()).collect();
        let kept = joints.map(|joints| {
            out.skins.push(craft_mesh::Skin { joints, ..skin.clone() });
            out.skins.len() - 1
        });
        if kept.is_none() {
            warnings.push(format!("skin {s} lost a joint, so it wasn't written"));
        }
        skins.insert(s, kept);
    }
    for node in &mut out.nodes {
        node.skin = node.skin.and_then(|s| skins.get(&s).copied().flatten());
    }
    if !source.animations.is_empty() {
        warnings.push(format!("{} animations weren't written: craft-mesh doesn't write glTF animations yet", source.animations.len()));
    }
    let bytes = craft_mesh::gltf::write_glb(&out, &Limits::default()).map_err(|e| format!("the glTF file couldn't be written: {e}"))?;
    Ok((bytes, warnings))
}

fn transform(node: &Node) -> Transform {
    if let Some(t) = &node.trs {
        let [x, y, z, w] = t.rotation;
        return Transform {
            translation: Vec3::from_array(t.translation.map(|v| v as f32)),
            rotation: Quat::from_xyzw(x as f32, y as f32, z as f32, w as f32).normalize(),
            scale: Vec3::from_array(t.scale.map(|v| v as f32)),
        };
    }
    let (scale, rotation, translation) = DMat4::from_cols_array(&node.transform).to_scale_rotation_translation();
    Transform { translation: translation.as_vec3(), rotation: rotation.as_quat().normalize(), scale: scale.as_vec3() }
}

fn matrix(t: &Transform) -> craft_mesh::Mat4 {
    t.matrix().as_dmat4().to_cols_array()
}

/// A file's mesh as the viewport draws it: every part's triangles, one vertex per distinct corner, with the file's
/// normals or, where it has none, normals averaged from the faces around each vertex.
fn tri_mesh(mesh: &craft_mesh::Mesh) -> Option<TriMesh> {
    let u = mesh.unified();
    let positions: Vec<Vec3> = u.positions.iter().map(|p| Vec3::from_array(p.map(|v| v as f32))).collect();
    let indices: Vec<u32> = u.parts.iter().flatten().flatten().copied().collect();
    if positions.is_empty() || indices.is_empty() {
        return None;
    }
    let normals = if u.normals.len() == positions.len() {
        u.normals.iter().map(|n| Vec3::from_array(n.map(|v| v as f32)).try_normalize().unwrap_or(Vec3::Y)).collect()
    } else {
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
    };
    Some(TriMesh { positions, normals, indices })
}

/// A mesh made in Loki 3D as craft-mesh writes it: one part of triangles, a normal per vertex.
fn craft_mesh_of(name: &str, mesh: &TriMesh) -> craft_mesh::Mesh {
    let corners = mesh.indices.iter().map(|&i| Corner { position: i, normal: i, uv: NONE }).collect();
    craft_mesh::Mesh {
        name: name.to_owned(),
        positions: mesh.positions.iter().map(|p| p.as_dvec3().to_array()).collect(),
        normals: mesh.normals.iter().map(|n| n.as_dvec3().to_array()).collect(),
        parts: vec![Part { corners, ..Default::default() }],
        ..Default::default()
    }
}
