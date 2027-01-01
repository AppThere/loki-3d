//! Writes the files CI opens in other programs (scripts/interop.sh): a scene made here, as GLB and as each form of USD,
//! and files that went through a read and a write, so a program other than Loki 3D shows that both hold up.
//!
//! `cargo run -p l3d-io --example interop_samples -- <folder>`

use std::path::{Path, PathBuf};

use glam::{Quat, Vec3};
use l3d_core::Transform;
use l3d_io::usd::Format;
use l3d_io::{Carried, ExportObject, Imported, gltf, usd};
use l3d_mesh::TriMesh;

/// A small Z-up file in centimetres with a mesh bound to a material, as another program might have written it.
const MATERIAL_FILE: &str = r#"#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 0.01
    upAxis = "Z"
)

def Xform "World"
{
    double3 xformOp:translate = (100, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Mesh "Box" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [4, 4]
        int[] faceVertexIndices = [0, 1, 2, 3, 4, 5, 6, 7]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)]
        float3[] extent = [(0, 0, 0), (1, 1, 1)]
        rel material:binding = </World/Looks/Red>
        double3 xformOp:translate = (0, 0, 200)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Scope "Looks"
    {
        def Material "Red"
        {
            token outputs:surface.connect = </World/Looks/Red/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (1, 0, 0)
                token outputs:surface
            }
        }
    }
}
"#;

fn main() -> Result<(), String> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("name the folder to write the files into")?);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;

    // A scene made here: a stand with a ball on it, turned and scaled, and a triangle on its own.
    let ball = TriMesh::icosphere(0.5, 2)?;
    let triangle = TriMesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], normals: vec![Vec3::Z; 3], indices: vec![0, 1, 2] };
    let stand = Transform { translation: Vec3::new(0.0, 1.0, 0.0), ..Transform::IDENTITY };
    let on_stand = Transform { translation: Vec3::Y, rotation: Quat::from_rotation_y(0.7), scale: Vec3::splat(0.5) };
    let beside = Transform { translation: Vec3::new(2.0, 0.0, 0.0), ..Transform::IDENTITY };
    let made = [
        ExportObject { name: "Stand", parent: None, transform: stand, source: None, mesh: None },
        ExportObject { name: "Ball", parent: Some(0), transform: on_stand, source: None, mesh: Some(&ball) },
        ExportObject { name: "Triangle", parent: None, transform: beside, source: None, mesh: Some(&triangle) },
    ];
    let empty = Carried::default();
    let (glb, _) = gltf::write(&empty, &made)?;
    save(&folder, "made.glb", &glb)?;
    for (format, ext) in forms() {
        save(&folder, &format!("made.{ext}"), &usd::write(&empty, &made, format)?.0)?;
    }

    // The GLB read back and written again.
    let read = gltf::read(&glb)?;
    save(&folder, "reread.glb", &gltf::write(&read.carried, &as_read(&read))?.0)?;

    // A file with a material, read and written back in each form.
    let read = usd::read(MATERIAL_FILE.as_bytes())?;
    for (format, ext) in forms() {
        save(&folder, &format!("material.{ext}"), &usd::write(&read.carried, &as_read(&read), format)?.0)?;
    }
    Ok(())
}

fn forms() -> [(Format, &'static str); 3] {
    [(Format::Usda, "usda"), (Format::Usdc, "usdc"), (Format::Usdz, "usdz")]
}

fn as_read(imported: &Imported) -> Vec<ExportObject<'_>> {
    imported
        .objects
        .iter()
        .map(|o| ExportObject { name: &o.name, parent: o.parent, transform: o.transform, source: Some(o.source), mesh: o.mesh.as_ref() })
        .collect()
}

fn save(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = folder.join(name);
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}
