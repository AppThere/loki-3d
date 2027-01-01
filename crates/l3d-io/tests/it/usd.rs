//! USD round trips, from a text file written here: a Z-up file in centimetres with a mesh bound to a material, a
//! class, a custom attribute and an animated transform, the kinds of thing a write must carry through untouched.

use glam::{DMat4, Vec3};
use l3d_core::Transform;
use l3d_io::usd::{Format, read, write};
use l3d_io::{ExportObject, Imported};
use l3d_mesh::TriMesh;
use openusd::sdf::Path;
use openusd::vt::Value;

const FILE: &str = r#"#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 0.01
    upAxis = "Z"
)

class "_Props"
{
    custom double weight = 1
}

def Xform "World" (
    kind = "component"
)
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
        rel material:binding = </World/Looks/Red>
        custom string note = "kept"
        double3 xformOp:translate = (0, 0, 200)
        float3 xformOp:rotateXYZ = (0, 0, 90)
        float3 xformOp:scale = (2, 2, 2)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ", "xformOp:scale"]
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

    def Xform "Spinner"
    {
        float xformOp:rotateZ.timeSamples = {
            0: 0,
            24: 360,
        }
        uniform token[] xformOpOrder = ["xformOp:rotateZ"]
    }
}
"#;

const FORMATS: [Format; 3] = [Format::Usda, Format::Usdc, Format::Usdz];

fn find<'a>(imported: &'a Imported, name: &str) -> Option<(usize, &'a l3d_io::ImportedObject)> {
    imported.objects.iter().enumerate().find(|(_, o)| o.name == name)
}

/// Each object's matrix in the scene, parents applied.
fn worlds(imported: &Imported) -> Vec<DMat4> {
    let mut out: Vec<DMat4> = Vec::with_capacity(imported.objects.len());
    for o in &imported.objects {
        let local = o.transform.matrix().as_dmat4();
        let parent = o.parent.and_then(|p| out.get(p).copied()).unwrap_or(DMat4::IDENTITY);
        out.push(parent * local);
    }
    out
}

fn as_read(imported: &Imported) -> Vec<ExportObject<'_>> {
    imported
        .objects
        .iter()
        .map(|o| ExportObject { name: &o.name, parent: o.parent, transform: o.transform, source: Some(o.source), mesh: o.mesh.as_ref() })
        .collect()
}

/// The layer a written file holds, whichever of the three forms it is in.
fn layer(bytes: &[u8]) -> Result<openusd::sdf::Data, String> {
    if bytes.starts_with(b"#usda") {
        return openusd::usda::parse(std::str::from_utf8(bytes).map_err(|e| e.to_string())?).map_err(|e| e.to_string());
    }
    if bytes.starts_with(b"PK") {
        let mut archive = openusd::usdz::Archive::from_bytes(bytes.to_vec()).map_err(|e| e.to_string())?;
        let root = archive.read_root().map_err(|e| e.to_string())?;
        return openusd::sdf::Data::from_abstract(&*root).map_err(|e| e.to_string());
    }
    let crate_data = openusd::usdc::CrateData::open(bytes.to_vec(), true).map_err(|e| e.to_string())?;
    openusd::sdf::Data::from_abstract(&crate_data).map_err(|e| e.to_string())
}

fn field(data: &openusd::sdf::Data, path: &str, key: &str) -> Option<Value> {
    data.spec(&Path::new(path).ok()?)?.get(key).cloned()
}

fn targets(data: &openusd::sdf::Data, path: &str, key: &str) -> Vec<String> {
    match field(data, path, key) {
        Some(Value::PathListOp(op)) => op.iter().map(|p| p.as_str().to_owned()).collect(),
        _ => Vec::new(),
    }
}

fn tokens(data: &openusd::sdf::Data, path: &str, key: &str) -> Vec<String> {
    match field(data, path, key) {
        Some(Value::TokenVec(v)) => v.iter().map(|t| t.as_str().to_owned()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn a_z_up_file_in_centimetres_stands_up_in_metres() {
    let imported = read(FILE.as_bytes()).unwrap();
    let names: Vec<&str> = imported.objects.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["World", "Box", "Looks", "Spinner"], "the material and its shader aren't objects of their own");
    let world = worlds(&imported);
    let (w, _) = find(&imported, "World").unwrap();
    let (b, boxed) = find(&imported, "Box").unwrap();
    // The box sits 200 centimetres up the file's Z axis from World: two metres up the scene's Y.
    let rise = world[b].w_axis.truncate() - world[w].w_axis.truncate();
    assert!((rise.y - 2.0).abs() < 1e-4 && rise.x.abs() < 1e-4 && rise.z.abs() < 1e-4, "{rise:?}");
    // Its two square faces come in as two triangles each, and keep their size: 1 unit scaled by 2 is 2 centimetres.
    let mesh = boxed.mesh.as_ref().unwrap();
    assert_eq!(mesh.triangle_count(), 4);
    let (lo, hi) = mesh.bounds().unwrap();
    let span = world[b].transform_vector3((hi - lo).as_dvec3());
    assert!((span.length() - 0.02 * 3f64.sqrt()).abs() < 1e-5, "{span:?}");
    assert!(imported.warnings.iter().any(|w| w.contains("Spinner")), "the animation is mentioned: {:?}", imported.warnings);
}

#[test]
fn every_form_keeps_the_scene_and_what_it_does_not_model() {
    let imported = read(FILE.as_bytes()).unwrap();
    for format in FORMATS {
        let (bytes, warnings) = write(&imported.carried, &as_read(&imported), format).unwrap();
        assert!(warnings.is_empty(), "{format:?}: {warnings:?}");
        let again = read(&bytes).unwrap();
        let names = |i: &Imported| i.objects.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&again), names(&imported), "{format:?}");
        for (a, b) in worlds(&again).iter().zip(worlds(&imported)) {
            assert!(a.abs_diff_eq(b, 1e-5), "{format:?}: {a:?} moved from {b:?}");
        }
        let data = layer(&bytes).unwrap();
        assert_eq!(targets(&data, "/World/Box.material:binding", "targetPaths"), ["/World/Looks/Red"], "{format:?}");
        assert!(field(&data, "/World/Looks/Red/Surface.inputs:diffuseColor", "default").is_some(), "{format:?}");
        assert!(field(&data, "/World/Box.note", "default").is_some(), "{format:?}");
        assert!(field(&data, "/_Props.weight", "default").is_some(), "{format:?}: the class is kept");
        assert!(field(&data, "/World/Spinner.xformOp:rotateZ", "timeSamples").is_some(), "{format:?}: the animation is kept");
        // Nothing was moved, so each object keeps its own transform steps.
        assert_eq!(tokens(&data, "/World/Box", "xformOpOrder").len(), 0, "order is an attribute, not a prim field");
        assert_eq!(tokens(&data, "/World/Box.xformOpOrder", "default").len(), 3, "{format:?}");
        assert!(matches!(field(&data, "/", "upAxis"), Some(Value::Token(t)) if t.as_str() == "Z"), "{format:?}");
    }
}

#[test]
fn renamed_and_moved_prims_keep_their_links() {
    let imported = read(FILE.as_bytes()).unwrap();
    let mut objects = as_read(&imported);
    let (b, _) = find(&imported, "Box").unwrap();
    let (l, _) = find(&imported, "Looks").unwrap();
    objects[b].name = "Crate";
    objects[l].name = "Materials";
    // Lift the materials out from under World, keeping where they are.
    objects[l].parent = None;
    let moved = Transform { translation: objects[b].transform.translation + Vec3::X, ..objects[b].transform };
    objects[b].transform = moved;
    let (bytes, warnings) = write(&imported.carried, &objects, Format::Usda).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let data = layer(&bytes).unwrap();
    assert_eq!(targets(&data, "/World/Crate.material:binding", "targetPaths"), ["/Materials/Red"]);
    assert_eq!(targets(&data, "/Materials/Red.outputs:surface", "connectionPaths"), ["/Materials/Red/Surface.outputs:surface"]);
    // Only the box was moved: it gets one matrix, and World keeps its own step.
    assert_eq!(tokens(&data, "/World/Crate.xformOpOrder", "default"), ["xformOp:transform"]);
    assert!(field(&data, "/World/Crate.xformOp:rotateXYZ", "default").is_none(), "the old steps are gone");
    assert_eq!(tokens(&data, "/World.xformOpOrder", "default"), ["xformOp:translate"]);
    let again = read(&bytes).unwrap();
    let (b2, _) = find(&again, "Crate").unwrap();
    let local = again.objects[b2].transform.matrix().as_dmat4();
    assert!(local.abs_diff_eq(moved.matrix().as_dmat4(), 1e-5), "the box is where it was put");
}

#[test]
fn a_deleted_material_is_reported_and_an_added_mesh_is_written() {
    let imported = read(FILE.as_bytes()).unwrap();
    let mut objects: Vec<ExportObject<'_>> = as_read(&imported).into_iter().filter(|o| o.name != "Looks").collect();
    for o in &mut objects {
        o.parent = o.parent.map(|p| if p >= 2 { p - 1 } else { p });
    }
    let added = TriMesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], normals: vec![Vec3::Z; 3], indices: vec![0, 1, 2] };
    objects.push(ExportObject { name: "Added piece", parent: None, transform: Transform::IDENTITY, source: None, mesh: Some(&added) });
    let (bytes, warnings) = write(&imported.carried, &objects, Format::Usdc).unwrap();
    assert!(warnings.iter().any(|w| w.contains("deleted")), "{warnings:?}");
    let again = read(&bytes).unwrap();
    let (_, piece) = find(&again, "Added_piece").unwrap();
    assert_eq!(piece.mesh.as_ref().map(TriMesh::triangle_count), Some(1));
    assert!(find(&again, "Looks").is_none());
}

#[test]
fn a_new_scene_is_written_y_up_in_metres() {
    let added = TriMesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], normals: vec![Vec3::Z; 3], indices: vec![0, 1, 2] };
    let at = Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..Transform::IDENTITY };
    let objects = [ExportObject { name: "Tri", parent: None, transform: at, source: None, mesh: Some(&added) }];
    let (bytes, _) = write(&Default::default(), &objects, Format::Usda).unwrap();
    let data = layer(&bytes).unwrap();
    assert!(matches!(field(&data, "/", "upAxis"), Some(Value::Token(t)) if t.as_str() == "Y"));
    assert!(matches!(field(&data, "/", "defaultPrim"), Some(Value::Token(t)) if t.as_str() == "Tri"));
    let again = read(&bytes).unwrap();
    assert!(again.objects[0].transform.translation.abs_diff_eq(at.translation, 1e-5));
}

#[test]
fn a_file_that_is_not_usd_is_refused() {
    assert!(read(b"\x00\x01 not a scene").is_err());
    assert!(read(b"#usda 1.0\ndef Xform \"Broken\" {").is_err());
}

#[test]
fn a_package_keeps_its_other_files() -> Result<(), String> {
    let mut package = openusd::usdz::ArchiveWriter::new(std::io::Cursor::new(Vec::new()));
    package.add_layer("scene.usda", FILE.as_bytes()).map_err(|e| e.to_string())?;
    package.add_layer("textures/red.png", b"not really a picture").map_err(|e| e.to_string())?;
    let bytes = package.finish().map_err(|e| e.to_string())?.into_inner();
    let imported = read(&bytes)?;
    let (written, warnings) = write(&imported.carried, &as_read(&imported), Format::Usdz)?;
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut archive = openusd::usdz::Archive::from_bytes(written).map_err(|e| e.to_string())?;
    let texture = archive.entry("textures/red.png").map_err(|e| e.to_string())?;
    assert_eq!(&texture[..], b"not really a picture");
    let (_, warnings) = write(&imported.carried, &as_read(&imported), Format::Usda)?;
    assert!(warnings.iter().any(|w| w.contains(".usdz")), "the text file can't hold the texture, and says so");
    Ok(())
}

/// Every cut-off and many scrambled copies of a good file, in each form: each is read or refused, never a crash.
#[test]
fn damaged_files_are_refused_or_read_but_never_crash() {
    let imported = read(FILE.as_bytes()).unwrap();
    let mut seed = 12345u64;
    for format in FORMATS {
        let (bytes, _) = write(&imported.carried, &as_read(&imported), format).unwrap();
        for cut in (0..bytes.len()).step_by(7) {
            let _ = read(&bytes[..cut]);
        }
        for _ in 0..1000 {
            let mut b = bytes.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let i = (seed >> 33) as usize % b.len();
                b[i] = (seed >> 13) as u8;
            }
            let _ = read(&b);
        }
    }
}
