//! Loki 3D's own project file, `.loki3d`: everything a document holds, so it reopens as it was saved.
//!
//! A project file is a zip package. Its first entry is `document.json`:
//!
//! ```json
//! { "format": "loki3d", "version": 1, "generator": "Loki 3D 0.1.0", "last_id": 7,
//!   "source": { "format": "gltf", "entry": "source/original" },
//!   "objects": [ { "id": 3, "name": "Ball", "kind": "mesh", "parent": 1,
//!                  "translation": [0, 1, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1],
//!                  "source": 2, "mesh": "meshes/3.bin", "polygons": "polygons/3.bin" } ] }
//! ```
//!
//! * `last_id` is the highest id the document has handed out, so that a deleted object's id isn't handed out again.
//! * `source`, or `null`, is the glTF or USD file the document was opened from, kept whole in the package, so that
//!   what Loki 3D doesn't model yet (materials, skins, animation) comes back when the document is written out again.
//!   An object's `source` is which of that file's objects it came from.
//! * Objects are listed in the scene's order; a `parent` is another object's id. `rotation` is a unit quaternion as
//!   `[x, y, z, w]`.
//! * A mesh object's geometry is the entry its `mesh` names, in Loki 3D's own little-endian layout: the bytes
//!   `L3DM`, a `u32` version (1), a `u32` vertex count and a `u32` index count, then each vertex's position as three
//!   `f32`s, each vertex's normal as three `f32`s, and the indices as `u32`s, three to a triangle.
//! * A mesh object made or edited as polygons also has them, in the entry its `polygons` names: the bytes `L3DP`, a
//!   `u32` version (1), then `u32` counts of points, faces and corners, each point as three `f32`s, each face's number
//!   of corners as a `u32`, and every face's corners in turn as `u32` indices into the points. Its `mesh` is those
//!   polygons cut into triangles, so a reader that doesn't know `polygons` still shows the shape. Polygons with UV
//!   seams or texture places are written as version 2, which goes on with a `u32` count of seams, each seam as the
//!   `u32` indices of its two points, then a `u32` that is 1 when texture places follow and 0 when none do, and the
//!   places: two `f32`s for every corner, in the order of the corners, with not-a-number for a corner with none.
//! * A mesh object with a modifier stack lists it under `modifiers`, first to last, each as
//!   `{"type", "name", "enabled", …settings}` (for example `{"type": "mirror", "name": "Mirror", "enabled": true,
//!   "axes": [true, false, false], "merge": true, "distance": 0.001}`). The stack runs over its `polygons`, and its
//!   `mesh` is the result, so a reader that doesn't know `modifiers` still shows the finished shape. This file only
//!   carries the stack; the engine reads each entry.
//!
//! The format is versioned from the first file. A reader refuses a version newer than it knows, and keys it doesn't
//! know are left alone, so a newer version can add them. A damaged part is left out with a warning rather than
//! failing the whole file, as long as `document.json` itself can be read.

use std::collections::HashSet;
use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};
use l3d_core::{Id, ObjectKind, Transform};
use l3d_mesh::{EditMesh, PolygonData, TriMesh};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{Carried, Source};

/// The file extension, without its dot.
pub const EXTENSION: &str = "loki3d";

/// The newest version this build reads and the one it writes.
pub const VERSION: u64 = 1;

/// The largest entry a reader unpacks, so a damaged or hostile package can't ask for more memory than a real
/// document would ever need.
const MAX_ENTRY: u64 = 2 << 30;

const MESH_MAGIC: &[u8; 4] = b"L3DM";
const MESH_VERSION: u32 = 1;
const POLYGONS_MAGIC: &[u8; 4] = b"L3DP";
/// The polygons' layout: version 2 adds seams and texture places, and is written only when a mesh has some, so a mesh
/// without them reads in older versions of Loki 3D.
const POLYGONS_VERSION: u32 = 2;

/// One object of a project.
#[derive(Clone, Debug)]
pub struct ProjectObject {
    pub id: Id,
    pub name: String,
    pub kind: ObjectKind,
    pub parent: Option<Id>,
    pub transform: Transform,
    /// Which object of the carried file it came from.
    pub source: Option<Source>,
    /// The geometry of a mesh object.
    pub mesh: Option<Arc<TriMesh>>,
    /// The same geometry as polygons, for a mesh made or edited as polygons; its `mesh` is then these cut into
    /// triangles.
    pub polygons: Option<Arc<EditMesh>>,
    /// The modifier stack that runs over `polygons`, first to last, each as JSON; empty for none.
    pub modifiers: Vec<Value>,
}

/// A document as a project file holds it.
#[derive(Clone, Debug, Default)]
pub struct Project {
    /// The objects in the scene's order. A parent may come after its child.
    pub objects: Vec<ProjectObject>,
    /// The highest id the document has handed out.
    pub last_id: u64,
    /// The file the document was opened from.
    pub carried: Carried,
}

/// Writes a project file: the objects in the scene's order, the highest id the document has handed out, and the file
/// it was opened from. `generator` names the program and its version, for whoever reads the file later.
pub fn write(objects: &[ProjectObject], last_id: u64, carried: &Carried, generator: &str) -> Result<Vec<u8>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("the project file couldn't be written: {e}");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let source = carried.original().map(|(format, bytes)| {
        let entry = "source/original".to_owned();
        entries.push((entry.clone(), bytes.to_vec()));
        json!({"format": format, "entry": entry})
    });
    let mut listed = Vec::with_capacity(objects.len());
    for o in objects {
        let mesh = match (&o.mesh, o.kind) {
            (Some(mesh), ObjectKind::Mesh) => {
                let entry = format!("meshes/{}.bin", o.id.get());
                entries.push((entry.clone(), encode_mesh(mesh)?));
                Value::String(entry)
            }
            _ => Value::Null,
        };
        let polygons = match (&o.polygons, o.kind) {
            (Some(polygons), ObjectKind::Mesh) => {
                let entry = format!("polygons/{}.bin", o.id.get());
                entries.push((entry.clone(), encode_polygons(polygons)?));
                Value::String(entry)
            }
            _ => Value::Null,
        };
        let r = o.transform.rotation;
        listed.push(json!({
            "id": o.id.get(),
            "name": o.name,
            "kind": o.kind.name(),
            "parent": o.parent.map(Id::get),
            "translation": o.transform.translation.to_array(),
            "rotation": [r.x, r.y, r.z, r.w],
            "scale": o.transform.scale.to_array(),
            "source": o.source.map(|s| s.0),
            "mesh": mesh,
            "polygons": polygons,
        }));
        if !o.modifiers.is_empty()
            && let Some(Value::Object(fields)) = listed.last_mut()
        {
            fields.insert("modifiers".to_owned(), Value::Array(o.modifiers.clone()));
        }
    }
    let document = json!({
        "format": EXTENSION,
        "version": VERSION,
        "generator": generator,
        "last_id": last_id,
        "source": source,
        "objects": listed,
    });
    let text = serde_json::to_vec_pretty(&document).map_err(|e| fail(&e))?;
    zip.start_file("document.json", packed).map_err(|e| fail(&e))?;
    zip.write_all(&text).map_err(|e| fail(&e))?;
    for (name, bytes) in entries {
        zip.start_file(name, packed).map_err(|e| fail(&e))?;
        zip.write_all(&bytes).map_err(|e| fail(&e))?;
    }
    Ok(zip.finish().map_err(|e| fail(&e))?.into_inner())
}

/// Reads a project file, and answers what was damaged and left out, in words a person can read.
pub fn read(bytes: &[u8]) -> Result<(Project, Vec<String>), String> {
    let bad = |why: &dyn std::fmt::Display| format!("this isn't a Loki 3D project file that can be read: {why}");
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad(&e))?;
    let text = entry(&mut zip, "document.json").map_err(|e| bad(&e))?;
    let document: Value = serde_json::from_slice(&text).map_err(|e| bad(&e))?;
    if document.get("format").and_then(Value::as_str) != Some(EXTENSION) {
        return Err(bad(&"its document.json doesn't say it's one"));
    }
    let version = document.get("version").and_then(Value::as_u64).ok_or_else(|| bad(&"it has no version"))?;
    if version > VERSION {
        return Err(format!("this project was saved by a newer Loki 3D (file version {version}); this one reads up to version {VERSION}"));
    }
    let mut warnings = Vec::new();

    let carried = match document.get("source") {
        None | Some(Value::Null) => Carried::default(),
        Some(source) => read_source(&mut zip, source).unwrap_or_else(|why| {
            warnings.push(format!(
                "the file the project was opened from couldn't be read back ({why}), so what Loki 3D doesn't model yet won't be written out"
            ));
            Carried::default()
        }),
    };

    let list = document.get("objects").and_then(Value::as_array).ok_or_else(|| bad(&"it has no list of objects"))?;
    let mut objects: Vec<ProjectObject> = Vec::with_capacity(list.len());
    let mut seen = HashSet::new();
    for (n, o) in list.iter().enumerate() {
        let Some(id) = o.get("id").and_then(Value::as_u64).map(Id::from_raw) else {
            warnings.push(format!("object {n} in the file has no id and was left out"));
            continue;
        };
        if !seen.insert(id) {
            warnings.push(format!("two objects in the file have the id {}; only the first was kept", id.get()));
            continue;
        }
        let name =
            o.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map_or_else(|| format!("Object {}", id.get()), str::to_owned);
        let transform = read_transform(o).unwrap_or_else(|| {
            warnings.push(format!("{name} had a damaged transform and was put at the origin"));
            Transform::IDENTITY
        });
        let source = match o.get("source").and_then(Value::as_u64).and_then(|s| usize::try_from(s).ok()).map(Source) {
            Some(s) if carried.holds(s) => Some(s),
            Some(_) => {
                warnings.push(format!("{name} came from an object the original file doesn't have any more"));
                None
            }
            None => None,
        };
        let mut kind = match o.get("kind").and_then(Value::as_str) {
            Some("mesh") => ObjectKind::Mesh,
            Some("empty") => ObjectKind::Empty,
            other => {
                warnings.push(format!("{name} is of a kind this Loki 3D doesn't know ({}) and was read as an empty", other.unwrap_or("none")));
                ObjectKind::Empty
            }
        };
        let mesh = match (kind, o.get("mesh").and_then(Value::as_str)) {
            (ObjectKind::Mesh, Some(path)) => match entry(&mut zip, path).map_err(|e| e.to_string()).and_then(|b| decode_mesh(&b)) {
                Ok(mesh) => Some(Arc::new(mesh)),
                Err(why) => {
                    warnings.push(format!("{name}'s mesh couldn't be read ({why}), so it was read as an empty"));
                    None
                }
            },
            (ObjectKind::Mesh, None) => {
                warnings.push(format!("{name} is a mesh with no geometry in the file, so it was read as an empty"));
                None
            }
            _ => None,
        };
        if mesh.is_none() {
            kind = ObjectKind::Empty;
        }
        let polygons = match (&mesh, o.get("polygons").and_then(Value::as_str)) {
            (Some(_), Some(path)) => match entry(&mut zip, path).map_err(|e| e.to_string()).and_then(|b| decode_polygons(&b)) {
                Ok(polygons) => Some(Arc::new(polygons)),
                Err(why) => {
                    warnings.push(format!("{name}'s polygons couldn't be read ({why}), so it was read as triangles"));
                    None
                }
            },
            _ => None,
        };
        let parent = o.get("parent").and_then(Value::as_u64).map(Id::from_raw);
        let modifiers = match (&polygons, o.get("modifiers")) {
            (_, None | Some(Value::Null)) => Vec::new(),
            (Some(_), Some(Value::Array(stack))) => stack.iter().filter(|m| m.is_object()).cloned().collect(),
            _ => {
                warnings.push(format!("{name}'s modifiers couldn't be read, so it was read as its finished shape"));
                Vec::new()
            }
        };
        objects.push(ProjectObject { id, name, kind, parent, transform, source, mesh, polygons, modifiers });
    }
    // A parent that isn't in the file, or one that would make a loop, is dropped.
    let ids: HashSet<Id> = objects.iter().map(|o| o.id).collect();
    for k in 0..objects.len() {
        let Some(parent) = objects[k].parent else { continue };
        if !ids.contains(&parent) || loops(&objects, objects[k].id) {
            warnings.push(format!("{}'s parent is missing or would make a loop, so it was put at the top of the scene", objects[k].name));
            objects[k].parent = None;
        }
    }
    let last_id = document.get("last_id").and_then(Value::as_u64).unwrap_or(0).max(objects.iter().map(|o| o.id.get()).max().unwrap_or(0));
    Ok((Project { objects, last_id, carried }, warnings))
}

/// Whether following parents up from `id` comes back to it.
fn loops(objects: &[ProjectObject], id: Id) -> bool {
    let mut at = id;
    for _ in 0..=objects.len() {
        match objects.iter().find(|o| o.id == at).and_then(|o| o.parent) {
            Some(p) if p == id => return true,
            Some(p) => at = p,
            None => return false,
        }
    }
    true
}

/// One entry of the package, whole, if it isn't bigger than a real document's would be.
fn entry(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, String> {
    let file = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let size = file.size();
    if size > MAX_ENTRY {
        return Err(format!("{name} says it is {size} bytes, more than a project could hold"));
    }
    let mut out = Vec::with_capacity(usize::try_from(size).unwrap_or(0).min(1 << 20));
    file.take(MAX_ENTRY + 1).read_to_end(&mut out).map_err(|e| format!("{name}: {e}"))?;
    if out.len() as u64 > MAX_ENTRY {
        return Err(format!("{name} is bigger than a project could hold"));
    }
    Ok(out)
}

fn read_source(zip: &mut ZipArchive<Cursor<&[u8]>>, source: &Value) -> Result<Carried, String> {
    let name = source.get("entry").and_then(Value::as_str).ok_or("it names no entry")?;
    let bytes = entry(zip, name)?;
    let imported = match source.get("format").and_then(Value::as_str) {
        Some("gltf") => crate::gltf::read(&bytes)?,
        Some("usd") => crate::usd::read(&bytes)?,
        other => return Err(format!("its format, {}, isn't one Loki 3D reads", other.unwrap_or("none"))),
    };
    Ok(imported.carried)
}

fn read_transform(o: &Value) -> Option<Transform> {
    let floats = |key: &str, n: usize| -> Option<Vec<f32>> {
        let list = o.get(key)?.as_array()?;
        let out: Vec<f32> = list.iter().filter_map(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite()).collect();
        (list.len() == n && out.len() == n).then_some(out)
    };
    let t = floats("translation", 3)?;
    let r = floats("rotation", 4)?;
    let s = floats("scale", 3)?;
    let rotation = Quat::from_xyzw(r[0], r[1], r[2], r[3]);
    if rotation.length_squared() < 1e-12 {
        return None;
    }
    Some(Transform { translation: Vec3::new(t[0], t[1], t[2]), rotation: rotation.normalize(), scale: Vec3::new(s[0], s[1], s[2]) })
}

/// A mesh in the project's layout (see the module's docs).
fn encode_mesh(mesh: &TriMesh) -> Result<Vec<u8>, String> {
    let too_big = || "a mesh has more vertices or indices than a project file can count".to_owned();
    let vertices = u32::try_from(mesh.positions.len()).map_err(|_| too_big())?;
    let indices = u32::try_from(mesh.indices.len()).map_err(|_| too_big())?;
    let mut out = Vec::with_capacity(16 + mesh.positions.len() * 24 + mesh.indices.len() * 4);
    out.extend_from_slice(MESH_MAGIC);
    for n in [MESH_VERSION, vertices, indices] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    for v in &mesh.positions {
        out.extend(v.to_array().iter().flat_map(|f| f.to_le_bytes()));
    }
    for k in 0..mesh.positions.len() {
        let n = mesh.normals.get(k).copied().unwrap_or(Vec3::Y);
        out.extend(n.to_array().iter().flat_map(|f| f.to_le_bytes()));
    }
    out.extend(mesh.indices.iter().flat_map(|i| i.to_le_bytes()));
    Ok(out)
}

/// A mesh back from the project's layout, checked: the counts must fit the bytes, every number must be finite, and
/// every index must name a vertex.
fn decode_mesh(bytes: &[u8]) -> Result<TriMesh, String> {
    let (head, rest) = bytes.split_first_chunk::<16>().ok_or("it is too short")?;
    let word = |k: usize| head.get(k..k + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_le_bytes).unwrap_or(0);
    if &head[..4] != MESH_MAGIC {
        return Err("it isn't a Loki 3D mesh".to_owned());
    }
    if word(4) != MESH_VERSION {
        return Err(format!("its layout, version {}, is newer than this Loki 3D reads", word(4)));
    }
    let (vertices, indices) = (word(8) as usize, word(12) as usize);
    let need = vertices.checked_mul(24).and_then(|v| indices.checked_mul(4).and_then(|i| v.checked_add(i))).ok_or("its counts are too big")?;
    if rest.len() != need {
        return Err("its counts don't match its size".to_owned());
    }
    if indices % 3 != 0 {
        return Err("its indices aren't whole triangles".to_owned());
    }
    let floats: Vec<f32> = rest[..vertices * 24].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    if floats.iter().any(|f| !f.is_finite()) {
        return Err("it has a number that isn't finite".to_owned());
    }
    let (p, n) = floats.split_at(vertices * 3);
    let vec3s = |f: &[f32]| f.as_chunks::<3>().0.iter().map(|c| Vec3::from_array(*c)).collect::<Vec<_>>();
    let index_list: Vec<u32> = rest[vertices * 24..].as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    if index_list.iter().any(|&i| i as usize >= vertices) {
        return Err("an index names a vertex it doesn't have".to_owned());
    }
    Ok(TriMesh { positions: vec3s(p), normals: vec3s(n), indices: index_list })
}

/// Polygons in the project's layout (see the module's docs).
fn encode_polygons(mesh: &EditMesh) -> Result<Vec<u8>, String> {
    let PolygonData { points, faces, seams, uvs } = mesh.to_polygon_data();
    let too_big = || "a mesh has more polygons than a project file can count".to_owned();
    let corners: usize = faces.iter().map(Vec::len).sum();
    let counts = [points.len(), faces.len(), corners].map(|n| u32::try_from(n).map_err(|_| too_big()));
    let marked = !seams.is_empty() || !uvs.is_empty();
    let mut out = Vec::with_capacity(20 + points.len() * 12 + faces.len() * 4 + corners * 4);
    out.extend_from_slice(POLYGONS_MAGIC);
    out.extend_from_slice(&(if marked { POLYGONS_VERSION } else { 1 }).to_le_bytes());
    for n in counts {
        out.extend_from_slice(&n?.to_le_bytes());
    }
    for p in &points {
        out.extend(p.to_array().iter().flat_map(|f| f.to_le_bytes()));
    }
    for f in &faces {
        out.extend_from_slice(&u32::try_from(f.len()).map_err(|_| too_big())?.to_le_bytes());
    }
    out.extend(faces.iter().flatten().flat_map(|i| i.to_le_bytes()));
    if marked {
        out.extend_from_slice(&u32::try_from(seams.len()).map_err(|_| too_big())?.to_le_bytes());
        out.extend(seams.iter().flatten().flat_map(|i| i.to_le_bytes()));
        out.extend_from_slice(&u32::from(!uvs.is_empty()).to_le_bytes());
        for uv in uvs.iter().flatten() {
            out.extend(uv.map_or([f32::NAN; 2], |uv| uv.to_array()).iter().flat_map(|f| f.to_le_bytes()));
        }
    }
    Ok(out)
}

/// Polygons back from the project's layout, checked: the counts must fit the bytes, every number must be finite, and
/// each face must be one the editable mesh can hold.
fn decode_polygons(bytes: &[u8]) -> Result<EditMesh, String> {
    let (head, rest) = bytes.split_first_chunk::<20>().ok_or("it is too short")?;
    let word = |k: usize| head.get(k..k + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_le_bytes).unwrap_or(0);
    if &head[..4] != POLYGONS_MAGIC {
        return Err("they aren't Loki 3D polygons".to_owned());
    }
    let version = word(4);
    if version == 0 || version > POLYGONS_VERSION {
        return Err(format!("their layout, version {version}, is newer than this Loki 3D reads"));
    }
    let (points, faces, corners) = (word(8) as usize, word(12) as usize, word(16) as usize);
    let need = points
        .checked_mul(12)
        .and_then(|p| faces.checked_mul(4).and_then(|f| p.checked_add(f)))
        .and_then(|n| corners.checked_mul(4).and_then(|c| n.checked_add(c)))
        .ok_or("their counts are too big")?;
    if rest.len() < need || (version == 1 && rest.len() != need) {
        return Err("their counts don't match their size".to_owned());
    }
    let (point_bytes, rest) = rest.split_at(points * 12);
    let (size_bytes, rest) = rest.split_at(faces * 4);
    let (corner_bytes, marks) = rest.split_at(corners * 4);
    let floats: Vec<f32> = point_bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let positions: Vec<Vec3> = floats.as_chunks::<3>().0.iter().map(|c| Vec3::from_array(*c)).collect();
    let sizes: Vec<usize> = size_bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) as usize).collect();
    if sizes.iter().try_fold(0usize, |sum, n| sum.checked_add(*n)) != Some(corners) {
        return Err("their faces don't add up to their corners".to_owned());
    }
    let all: Vec<u32> = corner_bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    let mut at = 0;
    let mut polygons = Vec::with_capacity(faces);
    for n in &sizes {
        polygons.push(all.get(at..at + n).ok_or("their faces don't add up to their corners")?.to_vec());
        at += n;
    }
    let mut data = PolygonData { points: positions, faces: polygons, seams: Vec::new(), uvs: Vec::new() };
    if version >= 2 {
        let words: Vec<u32> = marks.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        let seams = words.first().copied().unwrap_or(0) as usize;
        let pairs = words
            .get(1..seams.checked_mul(2).and_then(|n| n.checked_add(1)).ok_or("their counts are too big")?)
            .ok_or("their seams run past their end")?;
        data.seams = pairs.as_chunks::<2>().0.to_vec();
        let after = 1 + seams * 2;
        let places = match words.get(after) {
            Some(0) => 0,
            Some(1) => corners,
            _ => return Err("their texture places aren't marked".to_owned()),
        };
        if marks.len() != (after + 1 + places * 2) * 4 {
            return Err("their counts don't match their size".to_owned());
        }
        if places > 0 {
            let floats: Vec<f32> = words.iter().skip(after + 1).map(|w| f32::from_bits(*w)).collect();
            let mut uvs = floats.as_chunks::<2>().0.iter().map(|[u, v]| Some(Vec2::new(*u, *v)).filter(|uv| uv.is_finite()));
            data.uvs = sizes.iter().map(|n| uvs.by_ref().take(*n).collect()).collect();
        }
    } else if !marks.is_empty() {
        return Err("their counts don't match their size".to_owned());
    }
    EditMesh::from_polygon_data(&data)
}
