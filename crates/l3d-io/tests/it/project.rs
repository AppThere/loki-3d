//! Loki 3D's own project file: what goes in comes back, and a damaged file is read as far as it can be.

use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use glam::{Quat, Vec3};
use l3d_core::{Id, ObjectKind, Transform};
use l3d_io::project::{ProjectObject, read, write};
use l3d_io::{Carried, ExportObject};
use l3d_mesh::TriMesh;
use serde_json::Value;

fn object(id: u64, name: &str, parent: Option<u64>, transform: Transform, mesh: Option<TriMesh>) -> ProjectObject {
    ProjectObject {
        id: Id::from_raw(id),
        name: name.to_owned(),
        kind: if mesh.is_some() { ObjectKind::Mesh } else { ObjectKind::Empty },
        parent: parent.map(Id::from_raw),
        transform,
        source: None,
        mesh: mesh.map(Arc::new),
        polygons: None,
        modifiers: Vec::new(),
    }
}

/// A scene made here: a child listed before its parent, ids with gaps as after deletes, a turned and scaled mesh.
fn made() -> Result<Vec<ProjectObject>, String> {
    let turned = Transform { translation: Vec3::new(0.0, 2.0, 0.0), rotation: Quat::from_rotation_y(0.7), scale: Vec3::new(0.5, 1.0, 2.0) };
    Ok(vec![
        object(7, "Ball", Some(3), turned, Some(TriMesh::icosphere(0.5, 2)?)),
        object(3, "Stand", None, Transform { translation: Vec3::Y, ..Transform::IDENTITY }, None),
    ])
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// The package's entries, to change one the way a damaged or newer file would.
fn entries(bytes: &[u8]) -> Res<Vec<(String, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        out.push((f.name()?.into_owned(), data));
    }
    Ok(out)
}

fn pack(entries: &[(String, Vec<u8>)]) -> Res<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

/// The package with its `document.json` changed by `edit`.
fn with_document(bytes: &[u8], edit: impl FnOnce(&mut Value)) -> Res<Vec<u8>> {
    let mut all = entries(bytes)?;
    let doc = all.iter_mut().find(|(n, _)| n == "document.json").ok_or("no document.json")?;
    let mut value: Value = serde_json::from_slice(&doc.1)?;
    edit(&mut value);
    doc.1 = serde_json::to_vec(&value)?;
    pack(&all)
}

#[test]
fn a_project_comes_back_as_it_was_saved() {
    let objects = made().unwrap();
    let bytes = write(&objects, 12, &Carried::default(), "test").unwrap();
    let (project, warnings) = read(&bytes).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(project.last_id >= 12, "the ids of deleted objects stay used");
    assert_eq!(project.objects.len(), objects.len());
    for (a, b) in objects.iter().zip(&project.objects) {
        assert_eq!((a.id, &a.name, a.kind, a.parent), (b.id, &b.name, b.kind, b.parent));
        assert!(a.transform.translation.abs_diff_eq(b.transform.translation, 1e-6));
        assert!(a.transform.rotation.abs_diff_eq(b.transform.rotation, 1e-6));
        assert!(a.transform.scale.abs_diff_eq(b.transform.scale, 1e-6));
        assert_eq!(a.mesh, b.mesh, "the geometry comes back bit for bit");
    }
}

#[test]
fn a_project_opened_from_a_rigged_gltf_still_writes_its_skin() {
    let original = l3d_io::gltf::read(&super::rigged().unwrap()).unwrap();
    let objects: Vec<ProjectObject> = original
        .objects
        .iter()
        .enumerate()
        .map(|(k, o)| ProjectObject {
            id: Id::from_raw(k as u64 + 1),
            name: o.name.clone(),
            kind: if o.mesh.is_some() { ObjectKind::Mesh } else { ObjectKind::Empty },
            parent: o.parent.map(|p| Id::from_raw(p as u64 + 1)),
            transform: o.transform,
            source: Some(o.source),
            mesh: o.mesh.clone().map(Arc::new),
            polygons: None,
            modifiers: Vec::new(),
        })
        .collect();
    let bytes = write(&objects, objects.len() as u64, &original.carried, "test").unwrap();
    let (project, warnings) = read(&bytes).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let parent_at = |id: Option<Id>| id.and_then(|id| project.objects.iter().position(|o| o.id == id));
    let export: Vec<ExportObject<'_>> = project
        .objects
        .iter()
        .map(|o| ExportObject { name: &o.name, parent: parent_at(o.parent), transform: o.transform, source: o.source, mesh: o.mesh.as_deref() })
        .collect();
    let (glb, _) = l3d_io::gltf::write(&project.carried, &export).unwrap();
    let scene = craft_mesh::gltf::read(&glb, &craft_mesh::Limits::default(), &mut craft_mesh::no_external).unwrap();
    assert!(!scene.skins.is_empty(), "the skin kept in the project is written out again");
}

#[test]
fn a_newer_project_is_refused_with_the_reason() {
    let bytes = write(&made().unwrap(), 7, &Carried::default(), "test").unwrap();
    let newer = with_document(&bytes, |d| d["version"] = Value::from(99)).unwrap();
    let err = read(&newer).unwrap_err();
    assert!(err.contains("newer"), "{err}");
    assert!(read(b"not a zip").is_err());
}

#[test]
fn a_damaged_part_is_left_out_with_a_warning() {
    let bytes = write(&made().unwrap(), 7, &Carried::default(), "test").unwrap();
    let looped = with_document(&bytes, |d| d["objects"][1]["parent"] = Value::from(7)).unwrap();
    let (project, warnings) = read(&looped).unwrap();
    assert!(project.objects.iter().any(|o| o.parent.is_none()), "a loop is broken");
    assert!(!warnings.is_empty());

    let mut all = entries(&bytes).unwrap();
    let mesh = all.iter_mut().find(|(n, _)| n.starts_with("meshes/")).unwrap();
    mesh.1.truncate(mesh.1.len() / 2);
    let (project, warnings) = read(&pack(&all).unwrap()).unwrap();
    assert_eq!(project.objects.len(), 2, "every object is still read");
    assert!(project.objects.iter().all(|o| o.mesh.is_none()), "the damaged mesh is left out");
    assert!(warnings.iter().any(|w| w.contains("Ball")), "{warnings:?}");
}

#[test]
fn no_damaged_project_makes_the_reader_panic() {
    let bytes = write(&made().unwrap(), 7, &Carried::default(), "test").unwrap();
    for cut in (0..bytes.len()).step_by(97) {
        let _ = read(&bytes[..cut]);
    }
    let mut seed: u64 = 0x5eed;
    for _ in 0..500 {
        let mut scrambled = bytes.clone();
        for _ in 0..8 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let at = (seed >> 33) as usize % scrambled.len();
            scrambled[at] ^= (seed >> 17) as u8 | 1;
        }
        let _ = read(&scrambled);
    }
    // A well-formed package with nonsense in its document.
    for bad in [r#"{"format":"loki3d","version":1,"objects":[{"id":1,"kind":"mesh","mesh":"nowhere","rotation":[0,0,0,0]}]}"#, "[]", "{}"] {
        let _ = read(&pack(&[("document.json".to_owned(), bad.as_bytes().to_vec())]).unwrap());
    }
}

#[test]
fn polygons_come_back_as_polygons() {
    let torus = l3d_mesh::shapes::torus(1.0, 0.3, 12, 8).unwrap();
    let (triangles, _) = torus.to_tri_mesh();
    let mut ring = object(2, "Ring", None, Transform::IDENTITY, Some(triangles));
    ring.polygons = Some(Arc::new(torus.clone()));
    let bytes = write(&[ring], 2, &Carried::default(), "test").unwrap();
    let (project, warnings) = read(&bytes).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let back = project.objects[0].polygons.as_ref().expect("the polygons were dropped");
    assert_eq!((back.vert_count(), back.edge_count(), back.face_count()), (torus.vert_count(), torus.edge_count(), torus.face_count()));
    assert!(back.faces().all(|f| back.face_len(f) == Some(4)), "the quads came back as something else");
}

#[test]
fn damaged_polygons_fall_back_to_the_triangles() {
    let cube = l3d_mesh::shapes::cube(2.0).unwrap();
    let (triangles, _) = cube.to_tri_mesh();
    let mut box_ = object(1, "Box", None, Transform::IDENTITY, Some(triangles));
    box_.polygons = Some(Arc::new(cube));
    let bytes = write(&[box_], 1, &Carried::default(), "test").unwrap();
    // The package with its polygons cut short.
    let mut parts = entries(&bytes).unwrap();
    for (name, data) in &mut parts {
        if name.starts_with("polygons/") {
            data.truncate(data.len() - 3);
        }
    }
    let (project, warnings) = read(&pack(&parts).unwrap()).unwrap();
    assert!(project.objects[0].polygons.is_none());
    assert!(project.objects[0].mesh.is_some(), "the triangles should still be there");
    assert!(warnings.iter().any(|w| w.contains("Box") && w.contains("polygons")), "{warnings:?}");
}

#[test]
fn a_modifier_stack_comes_back_in_order_and_a_damaged_one_is_left_out_with_a_warning() {
    let cube = l3d_mesh::shapes::cube(2.0).unwrap();
    let (triangles, _) = cube.to_tri_mesh();
    let mut box_ = object(1, "Box", None, Transform::IDENTITY, Some(triangles));
    box_.polygons = Some(Arc::new(cube));
    box_.modifiers = vec![serde_json::json!({"type": "mirror", "name": "First"}), serde_json::json!({"type": "later", "name": "Second", "count": 3})];
    let bytes = write(&[box_], 1, &Carried::default(), "test").unwrap();
    let (project, warnings) = read(&bytes).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let names: Vec<&str> = project.objects[0].modifiers.iter().filter_map(|m| m["name"].as_str()).collect();
    assert_eq!(names, ["First", "Second"], "the stack keeps its order, and a type this build doesn't know is carried");

    let damaged = with_document(&bytes, |doc| doc["objects"][0]["modifiers"] = Value::from("nonsense")).unwrap();
    let (project, warnings) = read(&damaged).unwrap();
    assert!(project.objects[0].modifiers.is_empty());
    assert!(project.objects[0].polygons.is_some(), "the rest of the object still reads");
    assert!(warnings.iter().any(|w| w.contains("Box") && w.contains("modifiers")), "{warnings:?}");
}
