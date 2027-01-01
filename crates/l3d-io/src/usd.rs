//! USD through openusd: reads `.usda`, `.usdc` and `.usdz`, and writes any of the three.
//!
//! A file is read as the one layer it is: references, payloads and sublayers that name other files aren't followed,
//! and the warnings say so. Every `def` prim that places something becomes an object (Xform, Scope, Mesh, a prim
//! with no type, and so on); materials, shaders, geometry subsets and the like stay with the object above them and
//! move with it. A write starts from the layer that was read, so whatever Loki 3D doesn't model yet comes back: a
//! prim's other attributes, its metadata, relationships, variants, animation and the prims that aren't objects.
//!
//! The scene is Y up in metres, so a file's `upAxis` and `metersPerUnit` are applied to its top-level objects when it
//! is read and taken back out when it is written. Where a file doesn't say, USD's own fallbacks hold: Y up, and
//! centimetres (0.01 metres per unit). A new file is written Y up in metres.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use glam::{DMat4, DQuat, DVec3, Vec3};
use l3d_core::Transform;
use l3d_mesh::TriMesh;
use openusd::sdf::{self, AbstractData, Path, SpecData, SpecType, Specifier, Variability};
use openusd::vt::Value;
use openusd::{usda, usdc, usdz};

use crate::{Carried, ExportObject, File, Imported, ImportedObject, Source};

/// The three ways USD is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Text, `.usda`.
    Usda,
    /// Binary, `.usdc`.
    Usdc,
    /// A zip package holding a binary layer and, for a file read from one, the package's other files, `.usdz`.
    Usdz,
}

/// A USD file as it was read.
#[derive(Clone, Debug)]
pub struct UsdFile {
    data: sdf::Data,
    /// The prim each [`Source`] names, and the transform it was read with: while an object keeps that transform, its
    /// own transform steps are written back as they were.
    pub(crate) prims: Vec<(Path, Transform)>,
    /// The other files a `.usdz` package held (textures, mostly), by their names in the package.
    packaged: Packaged,
}

/// Files packed beside the layer in a `.usdz`, by their names in the package.
type Packaged = Vec<(String, Vec<u8>)>;

/// Prim types that place nothing of their own: they stay with the object above them rather than becoming objects.
const NOT_OBJECTS: &[&str] = &["Material", "Shader", "NodeGraph", "GeomSubset", "SkelAnimation", "BlendShape"];

/// Reads a `.usda`, `.usdc` or `.usdz` file, whichever the bytes are.
pub fn read(bytes: &[u8]) -> Result<Imported, String> {
    let (data, packaged) = parse(bytes)?;
    let mut warnings = Vec::new();
    if data.iter().any(|(_, s)| ["subLayers", "references", "payload"].iter().any(|k| names_files(s.get(k)))) {
        warnings.push("the file refers to other files, which aren't read".to_owned());
    }
    let correction = correction(&data);
    let mut objects = Vec::new();
    let mut prims = Vec::new();
    let mut stack: Vec<(Path, Option<usize>)> = children(&data, &Path::abs_root()).into_iter().rev().map(|p| (p, None)).collect();
    while let Some((path, parent)) = stack.pop() {
        let Some(spec) = data.spec(&path) else { continue };
        let type_name = token(spec.get("typeName")).unwrap_or_default();
        let is_def = matches!(spec.get("specifier"), Some(Value::Specifier(Specifier::Def)));
        if !is_def || NOT_OBJECTS.contains(&type_name) {
            continue;
        }
        let name = path.name().unwrap_or_default().to_owned();
        let mut animated = false;
        let local = local_matrix(&data, &path, &mut warnings, &mut animated);
        if animated {
            warnings.push(format!("{name} is animated; Loki 3D shows where it starts, and keeps the animation if it isn't moved"));
        }
        let placed = if parent.is_none() { correction * local } else { local };
        let placed_as = transform(placed);
        if !close(matrix(&placed_as), placed) {
            warnings.push(format!("{name} is skewed, which Loki 3D can't show yet; the skew is kept if it isn't moved"));
        }
        let mesh = if type_name == "Mesh" { mesh(&data, &path, &name, &mut warnings) } else { None };
        let at = objects.len();
        objects.push(ImportedObject { name, parent, transform: placed_as, mesh, source: Source(prims.len()) });
        prims.push((path.clone(), placed_as));
        stack.extend(children(&data, &path).into_iter().rev().map(|c| (c, Some(at))));
    }
    Ok(Imported { objects, carried: Carried::new(File::Usd(Box::new(UsdFile { data, prims, packaged })), bytes), warnings })
}

/// Writes the objects as USD. Objects from a USD `carried` keep everything the file had on them and under them; a
/// transform is written over the file's own only where the object was moved. Links to prims that moved follow them.
pub fn write(carried: &Carried, objects: &[ExportObject<'_>], format: Format) -> Result<(Vec<u8>, Vec<String>), String> {
    let file = match &carried.file {
        File::Usd(f) => Some(&**f),
        _ => None,
    };
    let base = file.map(|f| &f.data);
    let mut warnings = Vec::new();
    let mut out = sdf::Data::new();
    let root = Path::abs_root();
    let root_spec = out.create_spec(root.clone(), SpecType::PseudoRoot);
    match base.and_then(|b| b.spec(&root)) {
        Some(spec) => root_spec.fields.clone_from(&spec.fields),
        None => {
            root_spec.add("upAxis", Value::Token("Y".into()));
            root_spec.add("metersPerUnit", Value::Double(1.0));
        }
    }
    let to_file = base.map_or(DMat4::IDENTITY, correction).inverse();
    let object_paths: HashSet<&str> = file.map(|f| f.prims.iter().map(|(p, _)| p.as_str()).collect()).unwrap_or_default();
    let mut owned = base.map(|b| owners(b, &object_paths)).unwrap_or_default();

    // The prims no object brings (classes, overs and materials at the top) stay where they were.
    let mut reserved: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(base) = base {
        let names = copy_specs(base, &mut out, &owned.remove("").unwrap_or_default(), &root, &root)?;
        reserved.insert(root.as_str().to_owned(), names);
    }

    let mut paths: Vec<Path> = Vec::with_capacity(objects.len());
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut moved: Vec<(Path, Path)> = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        let parent = match o.parent {
            None => root.clone(),
            Some(p) => paths.get(p).filter(|_| p < i).cloned().ok_or_else(|| format!("{} is listed before its parent", o.name))?,
        };
        let kept = reserved.get(parent.as_str()).map_or(&[][..], Vec::as_slice);
        let taken = children.entry(parent.as_str().to_owned()).or_default();
        let name = unique(&sanitize(o.name), taken, kept);
        let path = parent.append_child(&name).map_err(|e| format!("{} can't be written: {e}", o.name))?;
        taken.push(name);
        let local = if o.parent.is_none() { to_file * matrix(&o.transform) } else { matrix(&o.transform) };
        match (base, o.source.and_then(|Source(s)| file.and_then(|f| f.prims.get(s)))) {
            (Some(base), Some((old, read))) => {
                let names = copy_specs(base, &mut out, owned.get(old.as_str()).map_or(&[][..], Vec::as_slice), old, &path)?;
                reserved.insert(path.as_str().to_owned(), names);
                if *old != path {
                    moved.push((old.clone(), path.clone()));
                }
                if !same(&o.transform, read) {
                    set_transform(&mut out, &path, local)?;
                }
            }
            _ => {
                let spec = out.create_spec(path.clone(), SpecType::Prim);
                spec.add("specifier", Value::Specifier(Specifier::Def));
                spec.add("typeName", Value::Token(if o.mesh.is_some() { "Mesh" } else { "Xform" }.into()));
                set_transform(&mut out, &path, local)?;
                if let Some(mesh) = o.mesh {
                    write_mesh(&mut out, &path, mesh)?;
                }
            }
        }
        paths.push(path);
    }

    // Each prim lists its children: the file's own that were copied with it, then the objects now under it.
    for path in std::iter::once(root.clone()).chain(paths.iter().cloned()) {
        let objects_here = children.remove(path.as_str()).unwrap_or_default();
        let Some(spec) = out.spec(&path) else { continue };
        let mut names: Vec<String> = token_list(spec.get("primChildren"))
            .into_iter()
            .filter(|n| !objects_here.contains(n) && path.append_child(n).is_ok_and(|c| out.has_spec(&c)))
            .collect();
        names.extend(objects_here);
        if let Some(spec) = out.spec_mut(&path) {
            set_field(spec, "primChildren", (!names.is_empty()).then(|| Value::TokenVec(names.iter().map(|n| n.as_str().into()).collect())));
        }
    }
    let roots = token_list(out.spec(&root).and_then(|s| s.get("primChildren")));
    if let Some(spec) = out.spec_mut(&root) {
        let default_prim = token(spec.get("defaultPrim")).map(str::to_owned);
        if default_prim.is_none_or(|d| !roots.contains(&d)) {
            set_field(spec, "defaultPrim", roots.first().map(|r| Value::Token(r.as_str().into())));
        }
    }

    let dangling = relink(&mut out, &mut moved);
    if dangling > 0 {
        warnings.push(format!("{dangling} links point at prims that were deleted"));
    }
    if format != Format::Usdz && file.is_some_and(|f| !f.packaged.is_empty()) {
        warnings.push("the files packed in the .usdz (its textures) are only written in a .usdz".to_owned());
    }
    let bytes = serialize(&out, format, file.map_or(&[][..], |f| &f.packaged)).map_err(|e| format!("the USD file couldn't be written: {e}"))?;
    Ok((bytes, warnings))
}

fn parse(bytes: &[u8]) -> Result<(sdf::Data, Packaged), String> {
    let bad = |e: &dyn std::fmt::Display| format!("the USD file couldn't be read: {e}");
    if bytes.starts_with(b"PXR-USDC") {
        let layer = usdc::CrateData::open(bytes.to_vec(), true).map_err(|e| bad(&e))?;
        return Ok((sdf::Data::from_abstract(&layer).map_err(|e| bad(&e))?, Vec::new()));
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let mut archive = usdz::Archive::from_bytes(bytes.to_vec()).map_err(|e| bad(&e))?;
        let root = archive.root_entry().map_err(|e| bad(&e))?.ok_or_else(|| bad(&"the package holds no layer"))?;
        let layer = archive.read_root().map_err(|e| bad(&e))?;
        let data = sdf::Data::from_abstract(&*layer).map_err(|e| bad(&e))?;
        let mut packaged = Vec::new();
        for name in archive.entry_names().map_err(|e| bad(&e))? {
            if name != root {
                packaged.push((name.clone(), archive.entry(&name).map_err(|e| bad(&e))?.to_vec()));
            }
        }
        return Ok((data, packaged));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad(&"it is neither text, binary USD nor a .usdz package"))?;
    Ok((usda::parse(text).map_err(|e| bad(&e))?, Vec::new()))
}

fn serialize(data: &sdf::Data, format: Format, packaged: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let binary = || -> Result<Vec<u8>, String> {
        let mut out = Cursor::new(Vec::new());
        usdc::CrateWriter::write(data, &mut out).map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    };
    match format {
        Format::Usda => usda::TextWriter::write_to_string(data).map(String::into_bytes).map_err(|e| e.to_string()),
        Format::Usdc => binary(),
        Format::Usdz => {
            let layer = binary()?;
            let mut archive = usdz::ArchiveWriter::new(Cursor::new(Vec::new()));
            // The layer goes first, as a package asks, under a name none of the packed files has.
            let name = (1..).map(|n| if n == 1 { "scene.usdc".to_owned() } else { format!("scene_{n}.usdc") });
            let name = name.take(packaged.len() + 1).find(|c| packaged.iter().all(|(p, _)| p != c)).unwrap_or_default();
            archive.add_layer(&name, &layer).map_err(|e| e.to_string())?;
            for (name, bytes) in packaged {
                archive.add_layer(name, bytes).map_err(|e| e.to_string())?;
            }
            Ok(archive.finish().map_err(|e| e.to_string())?.into_inner())
        }
    }
}

/// Whether a composition field names another file.
fn names_files(value: Option<&Value>) -> bool {
    match value {
        Some(Value::StringVec(v)) => !v.is_empty(),
        Some(Value::ReferenceListOp(op)) => op.iter().any(|r| !r.asset_path.is_empty()),
        Some(Value::PayloadListOp(op)) => op.iter().any(|p| !p.asset_path.is_empty()),
        Some(Value::Payload(p)) => !p.asset_path.is_empty(),
        _ => false,
    }
}

fn token(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Token(t)) => Some(t.as_str()),
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

fn token_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::TokenVec(v)) => v.iter().map(|t| t.as_str().to_owned()).collect(),
        _ => Vec::new(),
    }
}

fn set_field(spec: &mut SpecData, key: &str, value: Option<Value>) {
    spec.fields.retain(|(k, _)| k != key);
    if let Some(v) = value {
        spec.fields.push((key.to_owned(), v));
    }
}

fn children(data: &sdf::Data, path: &Path) -> Vec<Path> {
    token_list(data.spec(path).and_then(|s| s.get("primChildren"))).iter().filter_map(|n| path.append_child(n).ok()).collect()
}

/// What takes the file's top-level objects into the scene's Y up and metres.
fn correction(data: &sdf::Data) -> DMat4 {
    let root = data.spec(&Path::abs_root());
    let metres = match root.and_then(|r| r.get("metersPerUnit")) {
        Some(v) => scalar(v).filter(|m| m.is_finite() && *m > 0.0).unwrap_or(0.01),
        None => 0.01,
    };
    let up = if token(root.and_then(|r| r.get("upAxis"))) == Some("Z") { DMat4::from_rotation_x(-90f64.to_radians()) } else { DMat4::IDENTITY };
    DMat4::from_scale(DVec3::splat(metres)) * up
}

/// An attribute's value: its default, or where it has only time samples, the first of them.
fn value<'a>(data: &'a sdf::Data, prim: &Path, name: &str, animated: &mut bool) -> Option<&'a Value> {
    let spec = data.spec(&prim.append_property(name).ok()?)?;
    let samples = match spec.get("timeSamples") {
        Some(Value::TimeSamples(s)) if !s.is_empty() => Some(s),
        _ => None,
    };
    *animated |= samples.is_some();
    spec.get("default").or_else(|| samples.and_then(|s| s.first()).map(|(_, v)| v))
}

fn scalar(v: &Value) -> Option<f64> {
    match v {
        Value::Double(d) => Some(*d),
        Value::Float(f) => Some(f64::from(*f)),
        Value::Half(h) => Some(h.to_f64()),
        _ => None,
    }
}

fn vec3(v: &Value) -> Option<DVec3> {
    match v {
        Value::Vec3d(v) => Some(DVec3::new(v.x, v.y, v.z)),
        Value::Vec3f(v) => Some(DVec3::new(v.x.into(), v.y.into(), v.z.into())),
        Value::Vec3h(v) => Some(DVec3::new(v.x.to_f64(), v.y.to_f64(), v.z.to_f64())),
        _ => None,
    }
}

fn quat(v: &Value) -> Option<DQuat> {
    let q = match v {
        Value::Quatd(q) => DQuat::from_xyzw(q.x, q.y, q.z, q.w),
        Value::Quatf(q) => DQuat::from_xyzw(q.x.into(), q.y.into(), q.z.into(), q.w.into()),
        Value::Quath(q) => DQuat::from_xyzw(q.x.to_f64(), q.y.to_f64(), q.z.to_f64(), q.w.to_f64()),
        _ => return None,
    };
    Some(q.normalize())
}

fn axis_rotation(axis: char, degrees: f64) -> Option<DMat4> {
    let r = degrees.to_radians();
    match axis {
        'X' => Some(DMat4::from_rotation_x(r)),
        'Y' => Some(DMat4::from_rotation_y(r)),
        'Z' => Some(DMat4::from_rotation_z(r)),
        _ => None,
    }
}

/// A prim's transform from its `xformOpOrder`: each op after the ones before it, as USD composes them.
fn local_matrix(data: &sdf::Data, prim: &Path, warnings: &mut Vec<String>, animated: &mut bool) -> DMat4 {
    let name = prim.name().unwrap_or_default();
    let order = token_list(value(data, prim, "xformOpOrder", animated));
    let mut m = DMat4::IDENTITY;
    for entry in &order {
        if entry == "!resetXformStack!" {
            warnings.push(format!("{name} asks to ignore its parents' transforms, which Loki 3D doesn't do yet"));
            continue;
        }
        let (invert, op) = entry.strip_prefix("!invert!").map_or((false, entry.as_str()), |op| (true, op));
        let kind = op.strip_prefix("xformOp:").and_then(|r| r.split(':').next()).unwrap_or_default();
        let op_matrix = value(data, prim, op, animated).and_then(|v| match kind {
            "translate" => vec3(v).map(DMat4::from_translation),
            "scale" => vec3(v).map(DMat4::from_scale),
            "orient" => quat(v).map(DMat4::from_quat),
            "transform" => match v {
                Value::Matrix4d(m) => Some(DMat4::from_cols_array(&m.0)),
                _ => None,
            },
            "rotateX" | "rotateY" | "rotateZ" => kind.chars().last().and_then(|a| axis_rotation(a, scalar(v)?)),
            _ => {
                let axes = kind.strip_prefix("rotate").filter(|a| a.len() == 3)?;
                let angles = vec3(v)?;
                // rotateXYZ turns about X first, then Y, then Z.
                axes.chars().try_fold(DMat4::IDENTITY, |r, a| {
                    let degrees = match a {
                        'X' => angles.x,
                        'Y' => angles.y,
                        'Z' => angles.z,
                        _ => return None,
                    };
                    Some(axis_rotation(a, degrees)? * r)
                })
            }
        });
        match op_matrix {
            Some(op_m) => m *= if invert { op_m.inverse() } else { op_m },
            None => warnings.push(format!("{name}'s transform step {op} couldn't be read, so it's left out")),
        }
    }
    m
}

fn transform(m: DMat4) -> Transform {
    let (scale, rotation, translation) = m.to_scale_rotation_translation();
    Transform { translation: translation.as_vec3(), rotation: rotation.as_quat().normalize(), scale: scale.as_vec3() }
}

fn matrix(t: &Transform) -> DMat4 {
    t.matrix().as_dmat4()
}

/// Whether a transform is the one an object was read with, give or take rounding.
fn same(a: &Transform, b: &Transform) -> bool {
    a.translation.abs_diff_eq(b.translation, 1e-6 * (1.0 + b.translation.length()))
        && (a.rotation.abs_diff_eq(b.rotation, 1e-6) || a.rotation.abs_diff_eq(-b.rotation, 1e-6))
        && a.scale.abs_diff_eq(b.scale, 1e-6 * (1.0 + b.scale.length()))
}

/// Whether two matrices place things in the same spot, allowing for single-precision rounding.
fn close(a: DMat4, b: DMat4) -> bool {
    let size = b.to_cols_array().iter().fold(1.0f64, |m, v| m.max(v.abs()));
    a.abs_diff_eq(b, 1e-5 * size)
}

/// A Mesh prim's faces, each fanned into triangles, with the file's vertex normals where it has them.
fn mesh(data: &sdf::Data, prim: &Path, name: &str, warnings: &mut Vec<String>) -> Option<TriMesh> {
    let mut animated = false;
    let points: Vec<Vec3> = match value(data, prim, "points", &mut animated) {
        Some(Value::Vec3fVec(p)) => p.iter().map(|p| Vec3::new(p.x, p.y, p.z)).collect(),
        Some(Value::Vec3dVec(p)) => p.iter().map(|p| DVec3::new(p.x, p.y, p.z).as_vec3()).collect(),
        _ => Vec::new(),
    };
    let ints = |attr: &str, animated: &mut bool| match value(data, prim, attr, animated) {
        Some(Value::IntVec(v)) => v.clone(),
        _ => Vec::new(),
    };
    let counts = ints("faceVertexCounts", &mut animated);
    let corners = ints("faceVertexIndices", &mut animated);
    if animated {
        warnings.push(format!("{name}'s shape is animated; Loki 3D shows its first frame"));
    }
    let left_handed = token(value(data, prim, "orientation", &mut animated)) == Some("leftHanded");
    let mut indices = Vec::new();
    let mut at = 0usize;
    let mut broken = false;
    for &count in &counts {
        let Some(face) = usize::try_from(count).ok().and_then(|n| corners.get(at..at.checked_add(n)?)) else {
            broken = true;
            break;
        };
        at += face.len();
        let face: Option<Vec<u32>> = face.iter().map(|&i| u32::try_from(i).ok().filter(|&i| (i as usize) < points.len())).collect();
        let Some(face) = face else {
            broken = true;
            continue;
        };
        for k in 1..face.len().saturating_sub(1) {
            let (b, c) = if left_handed { (face[k + 1], face[k]) } else { (face[k], face[k + 1]) };
            indices.extend([face[0], b, c]);
        }
    }
    if broken {
        warnings.push(format!("some of {name}'s faces name points it doesn't have, so they're left out"));
    }
    let normals = match (value(data, prim, "normals", &mut animated), data.spec(&prim.append_property("normals").ok()?)) {
        (Some(Value::Vec3fVec(n)), Some(spec)) if matches!(token(spec.get("interpolation")), Some("vertex" | "varying")) => {
            Some(n.iter().map(|n| if left_handed { -Vec3::new(n.x, n.y, n.z) } else { Vec3::new(n.x, n.y, n.z) }).collect())
        }
        _ => None,
    };
    crate::tri_mesh(points, normals, indices)
}

/// The specs each object brings with it, by the object's path: its own properties and variants, and the prims under
/// it that aren't objects, with theirs. Those no object brings are under "".
fn owners(base: &sdf::Data, objects: &HashSet<&str>) -> HashMap<String, Vec<Path>> {
    let mut owned: HashMap<String, Vec<Path>> = HashMap::new();
    for (path, _) in base.iter() {
        if *path == Path::abs_root() {
            continue;
        }
        let owner = path.ancestors().find(|a| objects.contains(a.as_str())).map_or(String::new(), |a| a.as_str().to_owned());
        owned.entry(owner).or_default().push(path.clone());
    }
    owned
}

/// Copies specs from under `from` to the same places under `to`, and answers the names of the prims it put directly
/// under `to`.
fn copy_specs(base: &sdf::Data, out: &mut sdf::Data, specs: &[Path], from: &Path, to: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for path in specs {
        let Some(spec) = base.spec(path) else { continue };
        let target = path.replace_prefix(from, to).ok_or_else(|| format!("{path} couldn't be moved to {to}"))?;
        if spec.ty == SpecType::Prim && target.parent().as_ref() == Some(to) {
            names.extend(target.name().map(str::to_owned));
        }
        *out.create_spec(target, spec.ty) = spec.clone();
    }
    Ok(names)
}

fn add_property(out: &mut sdf::Data, prim: &Path, name: &str, type_name: &str, value: Value, uniform: bool) -> Result<(), String> {
    let path = prim.append_property(name).map_err(|e| e.to_string())?;
    let spec = out.create_spec(path, SpecType::Attribute);
    spec.add("typeName", Value::Token(type_name.into()));
    if uniform {
        spec.add("variability", Value::Variability(Variability::Uniform));
    }
    spec.add("default", value);
    if let Some(prim_spec) = out.spec_mut(prim) {
        let mut names = token_list(prim_spec.get("propertyChildren"));
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
        set_field(prim_spec, "propertyChildren", Some(Value::TokenVec(names.iter().map(|n| n.as_str().into()).collect())));
    }
    Ok(())
}

/// Replaces a prim's transform steps with one matrix.
fn set_transform(out: &mut sdf::Data, prim: &Path, m: DMat4) -> Result<(), String> {
    let old: Vec<String> = token_list(out.spec(prim).and_then(|s| s.get("propertyChildren")))
        .into_iter()
        .filter(|n| n.starts_with("xformOp:") || n == "xformOpOrder")
        .collect();
    for name in &old {
        if let Ok(p) = prim.append_property(name) {
            out.erase_spec(&p);
        }
    }
    if let Some(spec) = out.spec_mut(prim) {
        let kept: Vec<_> = token_list(spec.get("propertyChildren")).into_iter().filter(|n| !old.contains(n)).collect();
        set_field(spec, "propertyChildren", Some(Value::TokenVec(kept.iter().map(|n| n.as_str().into()).collect())));
    }
    add_property(out, prim, "xformOp:transform", "matrix4d", Value::Matrix4d(openusd::gf::Mat4d(m.to_cols_array())), false)?;
    add_property(out, prim, "xformOpOrder", "token[]", Value::TokenVec(vec!["xformOp:transform".into()]), true)
}

fn write_mesh(out: &mut sdf::Data, prim: &Path, mesh: &TriMesh) -> Result<(), String> {
    let v3 = |v: &Vec3| openusd::gf::Vec3f { x: v.x, y: v.y, z: v.z };
    let indices: Vec<i32> =
        mesh.indices.iter().map(|&i| i32::try_from(i).map_err(|_| "the mesh is too large for USD".to_owned())).collect::<Result<_, _>>()?;
    let (lo, hi) = mesh.positions.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    add_property(out, prim, "points", "point3f[]", Value::Vec3fVec(mesh.positions.iter().map(v3).collect()), false)?;
    add_property(out, prim, "faceVertexCounts", "int[]", Value::IntVec(vec![3; indices.len() / 3]), false)?;
    add_property(out, prim, "faceVertexIndices", "int[]", Value::IntVec(indices), false)?;
    add_property(out, prim, "normals", "normal3f[]", Value::Vec3fVec(mesh.normals.iter().map(v3).collect()), false)?;
    if let Ok(p) = prim.append_property("normals")
        && let Some(spec) = out.spec_mut(&p)
    {
        spec.add("interpolation", Value::Token("vertex".into()));
    }
    if !mesh.positions.is_empty() {
        add_property(out, prim, "extent", "float3[]", Value::Vec3fVec(vec![v3(&lo), v3(&hi)]), false)?;
    }
    // A triangle mesh made here is already the surface it means; a viewer mustn't smooth it again.
    add_property(out, prim, "subdivisionScheme", "token", Value::Token("none".into()), true)
}

/// Points relationships and connections at the prims' new places, and answers how many point at prims that are gone.
fn relink(out: &mut sdf::Data, moved: &mut [(Path, Path)]) -> usize {
    // The deepest first, so a prim that moved with its parent and on its own takes its own move.
    moved.sort_by_key(|(old, _)| std::cmp::Reverse(old.element_count()));
    let follow = |p: &mut Path| {
        if let Some(new) = moved.iter().find_map(|(old, new)| p.replace_prefix(old, new)) {
            *p = new;
        }
    };
    let mut targets = Vec::new();
    let paths: Vec<Path> = out.iter().map(|(p, _)| p.clone()).collect();
    for path in &paths {
        let Some(spec) = out.spec_mut(path) else { continue };
        for (key, value) in &mut spec.fields {
            if (key == "targetPaths" || key == "connectionPaths")
                && let Value::PathListOp(op) = value
            {
                op.update(follow);
                targets.extend(op.iter().map(Path::prim_path));
            }
        }
    }
    targets.iter().filter(|t| !out.has_spec(t)).count()
}

/// A name USD accepts: letters, digits and underscores, not starting with a digit.
fn sanitize(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert(0, '_');
    }
    s
}

/// The name, or the name with a number after it, whichever no sibling has.
fn unique(name: &str, taken: &[String], kept: &[String]) -> String {
    let free = |c: &str| !taken.iter().chain(kept).any(|t| t == c);
    if free(name) {
        return name.to_owned();
    }
    (2..).map(|n| format!("{name}_{n}")).find(|c| free(c)).unwrap_or_else(|| name.to_owned())
}
