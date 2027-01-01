//! Round trips through glTF and USD, with every file built here in code.

mod project;
mod usd;

use craft_mesh::{Corner, Limits, Mesh, NONE, Node, Part, Scene, Skin};
use glam::{Quat, Vec3};
use l3d_core::Transform;
use l3d_mesh::TriMesh;

use l3d_io::gltf::{read, write};
use l3d_io::{ExportObject, Imported};

const EPS: f64 = 1e-5;

/// A rigged strip made here in code: two bones under a rig, the second a child of the first, bending a quad whose top
/// two points follow the second bone. The skinned mesh sits at the top of the scene, as glTF asks. Written with craft-mesh, as any glTF exporter would.
fn rigged() -> craft_mesh::Result<Vec<u8>> {
    let corners = [0, 1, 2, 0, 2, 3].map(|i| Corner { position: i, normal: NONE, uv: NONE }).to_vec();
    let mesh = Mesh {
        name: "Strip".into(),
        positions: vec![[-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [0.5, 2.0, 0.0], [-0.5, 2.0, 0.0]],
        joints: vec![[0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
        parts: vec![Part { corners, ..Default::default() }],
        ..Default::default()
    };
    let lift = |y: f64| {
        let mut m = craft_mesh::IDENTITY;
        m[13] = y;
        m
    };
    let nodes = vec![
        Node { name: "Rig".into(), children: vec![1], ..Default::default() },
        Node { name: "Hip".into(), children: vec![2], ..Default::default() },
        Node { name: "Spine".into(), transform: lift(1.0), ..Default::default() },
        Node { name: "Body".into(), mesh: Some(0), skin: Some(0), ..Default::default() },
    ];
    let skin = Skin { name: "Skin".into(), joints: vec![1, 2], inverse_bind: vec![lift(0.0), lift(-1.0)] };
    let scene = Scene { meshes: vec![mesh], nodes, roots: vec![0, 3], skins: vec![skin], ..Default::default() };
    craft_mesh::gltf::write_glb(&scene, &Limits::default())
}

/// Every object back out as it came in, the way the engine writes a document it opened.
fn as_read(imported: &Imported) -> Vec<ExportObject<'_>> {
    imported
        .objects
        .iter()
        .map(|o| ExportObject { name: &o.name, parent: o.parent, transform: o.transform, source: Some(o.source), mesh: o.mesh.as_ref() })
        .collect()
}

fn reread(bytes: &[u8]) -> craft_mesh::Result<Scene> {
    craft_mesh::gltf::read(bytes, &Limits::default(), &mut craft_mesh::no_external)
}

fn node<'a>(scene: &'a Scene, name: &str) -> Option<&'a Node> {
    scene.nodes.iter().find(|n| n.name == name)
}

#[test]
fn a_rigged_file_keeps_its_hierarchy_mesh_and_skin_through_a_round_trip() {
    let original = reread(&rigged().unwrap()).unwrap();
    let imported = read(&rigged().unwrap()).unwrap();
    assert_eq!(imported.objects.len(), original.nodes.len());
    let body = imported.objects.iter().find(|o| o.name == "Body").unwrap();
    assert!(body.mesh.as_ref().is_some_and(|m| m.triangle_count() == 2), "the skinned mesh is drawn");
    let spine = imported.objects.iter().find(|o| o.name == "Spine").unwrap();
    assert_eq!(imported.objects[spine.parent.unwrap()].name, "Hip");

    let (bytes, warnings) = write(&imported.carried, &as_read(&imported)).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let back = reread(&bytes).unwrap();
    assert_eq!(back.nodes.len(), original.nodes.len());
    for n in &original.nodes {
        let b = node(&back, &n.name).unwrap();
        assert!(n.transform.iter().zip(&b.transform).all(|(x, y)| (x - y).abs() < EPS), "{} moved", n.name);
        let names = |s: &Scene, n: &Node| n.children.iter().map(|&c| s.nodes[c].name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&back, b), names(&original, n), "{}'s children changed", n.name);
    }
    let (skin, was) = (&back.skins[node(&back, "Body").unwrap().skin.unwrap()], &original.skins[0]);
    let joint_names = |s: &Scene, k: &Skin| k.joints.iter().map(|&j| s.nodes[j].name.clone()).collect::<Vec<_>>();
    assert_eq!(joint_names(&back, skin), joint_names(&original, was));
    assert!(skin.inverse_bind.iter().flatten().zip(was.inverse_bind.iter().flatten()).all(|(x, y)| (x - y).abs() < EPS));
    // The mesh comes back with the same points, each still bound to the same bone.
    let (m, o) = (&back.meshes[0], &original.meshes[0]);
    let bound = |m: &Mesh| {
        let mut v: Vec<_> = m.positions.iter().zip(&m.joints).map(|(p, j)| (p.map(|c| (c * 1e4).round() as i64), j[0])).collect();
        v.sort();
        v.dedup();
        v
    };
    assert_eq!(bound(m), bound(o));
}

#[test]
fn what_the_scene_changed_is_written_and_the_rest_is_kept() {
    let imported = read(&rigged().unwrap()).unwrap();
    let mut objects = as_read(&imported);
    let spine = objects.iter().position(|o| o.name == "Spine").unwrap();
    objects[spine].transform.rotation = Quat::from_rotation_z(0.5);
    let added = TriMesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], normals: vec![Vec3::Z; 3], indices: vec![0, 1, 2] };
    objects.push(ExportObject { name: "Added", parent: None, transform: Transform::IDENTITY, source: None, mesh: Some(&added) });

    let (bytes, _) = write(&imported.carried, &objects).unwrap();
    let back = reread(&bytes).unwrap();
    let turned = glam::DMat4::from_cols_array(&node(&back, "Spine").unwrap().transform).to_scale_rotation_translation().1;
    assert!(turned.angle_between(glam::DQuat::from_rotation_z(0.5)) < EPS);
    let new = node(&back, "Added").unwrap();
    assert_eq!(back.meshes[new.mesh.unwrap()].triangle_count(), 1);
    assert!(node(&back, "Body").unwrap().skin.is_some(), "the untouched skin is still there");
}

#[test]
fn deleting_a_bone_drops_its_skin_and_says_so() {
    let imported = read(&rigged().unwrap()).unwrap();
    let kept: Vec<_> = as_read(&imported).into_iter().filter(|o| o.name != "Spine").collect();
    let (bytes, warnings) = write(&imported.carried, &kept).unwrap();
    assert!(warnings.iter().any(|w| w.contains("skin")), "{warnings:?}");
    assert!(reread(&bytes).unwrap().skins.is_empty());
}

#[test]
fn a_file_that_is_not_gltf_is_refused() {
    assert!(read(b"not a model").is_err());
    assert!(read(&rigged().unwrap()[..40]).is_err());
}
