//! The modifier stack: what each modifier is, how it reads and writes as JSON, and how the stack runs.

use crate::boolean::{Operation, boolean_solids};
use glam::Vec3;
use l3d_mesh::EditMesh;
use serde_json::{Map, Value, json};

/// The most modifiers one object's stack holds.
pub const MAX_MODIFIERS: usize = 64;

/// One entry of a stack: a modifier with its settings, the name it shows under and whether it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Modifier {
    pub name: String,
    /// A modifier that is off stays in the stack with its settings and changes nothing.
    pub enabled: bool,
    pub kind: ModifierKind,
}

/// What a modifier does, with its settings.
#[derive(Clone, Debug, PartialEq)]
pub enum ModifierKind {
    Mirror(Mirror),
    Array(Array),
    Subdivision(Subdivision),
    Solidify(Solidify),
    Boolean(Boolean),
}

/// Boolean: cuts another object out of the mesh, joins the two, or keeps only the space they share. The other object
/// is named by its id, and the stack is given its surface when it runs; with no object, or one that is gone, the
/// modifier changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Boolean {
    pub operation: Operation,
    /// The id of the object the mesh is cut with or joined to.
    pub object: Option<u64>,
}

/// The surfaces of the objects a stack's boolean modifiers name, as triangles placed in the mesh's own space, or none
/// for an object that isn't there to use.
pub type Operands<'a> = &'a dyn Fn(u64) -> Option<Vec<[Vec3; 3]>>;

/// Solidify: gives a surface a thickness, adding a second shell behind it and, where the surface has open edges, a
/// rim that joins the two shells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solidify {
    /// How thick the result is, in the object's own units, measured along each vertex's normal.
    pub thickness: f32,
    /// Where the surface sits in the thickness: -1 keeps it as the outside, with the shell grown inward, 1 keeps it
    /// as the inside, and 0 puts it in the middle.
    pub offset: f32,
    /// Whether open edges get a rim of faces joining the two shells, so the result is closed.
    pub rim: bool,
}

impl Default for Solidify {
    fn default() -> Self {
        Self { thickness: 0.1, offset: -1.0, rim: true }
    }
}

/// Subdivision: smooths the mesh with Catmull-Clark, `level` times, through OpenSubdiv. Each level splits every face
/// into four-sided ones and pulls the points toward a smooth surface, so a rough cage draws as a rounded shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subdivision {
    /// How many times to subdivide, from 0 (the cage as it is) to [`crate::MAX_SUBDIVISION_LEVEL`].
    pub level: u32,
}

impl Default for Subdivision {
    fn default() -> Self {
        Self { level: 2 }
    }
}

/// The most copies an array makes.
pub const MAX_ARRAY_COUNT: u32 = 1000;

/// The most points an array's result may hold, so a large count on a large mesh is refused, not run out of memory.
const MAX_ARRAY_POINTS: usize = 1 << 22;

/// Array: repeats the mesh `count` times, each copy shifted from the one before by `relative` times the size of the
/// mesh's bounds plus `constant`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Array {
    /// How many pieces the result has, the original included, from 1 to [`MAX_ARRAY_COUNT`].
    pub count: u32,
    /// The shift between copies as a share of the mesh's size along each axis: `[1, 0, 0]` puts each copy just
    /// past the one before along X.
    pub relative: [f32; 3],
    /// A further shift between copies, in the object's own units.
    pub constant: [f32; 3],
    /// Whether vertices of a copy within `distance` of a vertex of the copy before are joined to it, so the copies
    /// make one piece.
    pub merge: bool,
    /// How near, in the object's own units, two vertices of neighbouring copies have to be to join.
    pub distance: f32,
}

impl Default for Array {
    fn default() -> Self {
        Self { count: 2, relative: [1.0, 0.0, 0.0], constant: [0.0; 3], merge: false, distance: 0.001 }
    }
}

/// Mirror: adds a copy of the mesh reflected across each chosen plane through the object's own origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mirror {
    /// Which planes to reflect across: the one at right angles to X, to Y and to Z, in that order. Two or three make
    /// a copy for every combination, four or eight pieces in all.
    pub axes: [bool; 3],
    /// Whether vertices within `distance` of a plane are put on it and shared by both halves, so the halves join.
    pub merge: bool,
    /// How near a plane, in the object's own units, a vertex has to be to be shared when `merge` is on.
    pub distance: f32,
}

impl Default for Mirror {
    fn default() -> Self {
        Self { axes: [true, false, false], merge: true, distance: 0.001 }
    }
}

impl Modifier {
    /// A new modifier of the type `kind` names (`mirror`), with its usual settings.
    pub fn new(kind: &str) -> Result<Self, String> {
        let kind = match kind {
            "mirror" => ModifierKind::Mirror(Mirror::default()),
            "array" => ModifierKind::Array(Array::default()),
            "subdivision" => ModifierKind::Subdivision(Subdivision::default()),
            "solidify" => ModifierKind::Solidify(Solidify::default()),
            "boolean" => ModifierKind::Boolean(Boolean::default()),
            other => {
                return Err(format!("there is no {other:?} modifier; the modifiers so far: mirror, array, subdivision, solidify, boolean"));
            }
        };
        let name = match kind {
            ModifierKind::Mirror(_) => "Mirror",
            ModifierKind::Array(_) => "Array",
            ModifierKind::Subdivision(_) => "Subdivision",
            ModifierKind::Solidify(_) => "Solidify",
            ModifierKind::Boolean(_) => "Boolean",
        };
        Ok(Self { name: name.to_owned(), enabled: true, kind })
    }

    /// The name the command interface and files use for the type.
    pub fn type_name(&self) -> &'static str {
        match self.kind {
            ModifierKind::Mirror(_) => "mirror",
            ModifierKind::Array(_) => "array",
            ModifierKind::Subdivision(_) => "subdivision",
            ModifierKind::Solidify(_) => "solidify",
            ModifierKind::Boolean(_) => "boolean",
        }
    }

    /// The modifier as the command interface and project files write it: `{"type", "name", "enabled", …settings}`.
    pub fn to_json(&self) -> Value {
        let mut out = json!({"type": self.type_name(), "name": self.name, "enabled": self.enabled});
        let settings = match &self.kind {
            ModifierKind::Mirror(m) => json!({"axes": m.axes, "merge": m.merge, "distance": m.distance}),
            ModifierKind::Array(a) => {
                json!({"count": a.count, "relative": a.relative, "constant": a.constant, "merge": a.merge, "distance": a.distance})
            }
            ModifierKind::Subdivision(d) => json!({"level": d.level}),
            ModifierKind::Solidify(d) => json!({"thickness": d.thickness, "offset": d.offset, "rim": d.rim}),
            ModifierKind::Boolean(b) => json!({"operation": b.operation.name(), "object": b.object}),
        };
        if let (Some(fields), Value::Object(settings)) = (out.as_object_mut(), settings) {
            fields.extend(settings);
        }
        out
    }

    /// A modifier read back from [`Modifier::to_json`]; settings it leaves out keep their usual values.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let kind = value.get("type").and_then(Value::as_str).ok_or("a modifier needs a \"type\"")?;
        let mut out = Self::new(kind)?;
        let mut rest = value.as_object().cloned().unwrap_or_default();
        rest.remove("type");
        out.set(&Value::Object(rest))?;
        Ok(out)
    }

    /// Changes the settings `changes` names, as `{"name", "enabled", …settings}`, all or none: a bad value or a
    /// setting this type doesn't have is refused and the modifier is left as it was.
    pub fn set(&mut self, changes: &Value) -> Result<(), String> {
        let empty = Map::new();
        let changes = match changes {
            Value::Object(fields) => fields,
            Value::Null => &empty,
            _ => return Err("a modifier's settings come as an object".to_owned()),
        };
        let mut next = self.clone();
        for (key, value) in changes {
            match (key.as_str(), &mut next.kind) {
                ("name", _) => {
                    let name = value.as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or("a modifier's name must be some text")?;
                    next.name = name.chars().take(64).collect();
                }
                ("enabled", _) => next.enabled = value.as_bool().ok_or("enabled must be true or false")?,
                ("axes", ModifierKind::Mirror(m)) => {
                    let axes = value.as_array().filter(|a| a.len() == 3).ok_or("axes must be three trues or falses, for X, Y and Z")?;
                    for (slot, v) in m.axes.iter_mut().zip(axes) {
                        *slot = v.as_bool().ok_or("axes must be three trues or falses, for X, Y and Z")?;
                    }
                }
                ("merge", ModifierKind::Mirror(Mirror { merge, .. }) | ModifierKind::Array(Array { merge, .. })) => {
                    *merge = value.as_bool().ok_or("merge must be true or false")?;
                }
                ("distance", ModifierKind::Mirror(Mirror { distance, .. }) | ModifierKind::Array(Array { distance, .. })) => {
                    *distance =
                        value.as_f64().filter(|d| d.is_finite() && *d >= 0.0 && *d <= 1e6).ok_or("distance must be a number from 0 up")? as f32;
                }
                ("count", ModifierKind::Array(a)) => {
                    a.count = value
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| (1..=MAX_ARRAY_COUNT).contains(n))
                        .ok_or_else(|| format!("count must be a whole number from 1 to {MAX_ARRAY_COUNT}"))?;
                }
                ("level", ModifierKind::Subdivision(d)) => {
                    d.level = value
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| *n <= crate::MAX_SUBDIVISION_LEVEL)
                        .ok_or_else(|| format!("level must be a whole number from 0 to {}", crate::MAX_SUBDIVISION_LEVEL))?;
                }
                ("thickness", ModifierKind::Solidify(d)) => {
                    d.thickness =
                        value.as_f64().filter(|t| t.is_finite() && t.abs() <= 1e6).ok_or("thickness must be a number, in the object's units")? as f32;
                }
                ("offset", ModifierKind::Solidify(d)) => {
                    d.offset = value.as_f64().filter(|o| (-1.0..=1.0).contains(o)).ok_or("offset must be a number from -1 to 1")? as f32;
                }
                ("rim", ModifierKind::Solidify(d)) => d.rim = value.as_bool().ok_or("rim must be true or false")?,
                ("operation", ModifierKind::Boolean(b)) => {
                    b.operation =
                        value.as_str().and_then(Operation::from_name).ok_or("operation must be \"difference\", \"union\" or \"intersect\"")?;
                }
                ("object", ModifierKind::Boolean(b)) => {
                    b.object = match value {
                        Value::Null => None,
                        v => Some(v.as_u64().filter(|id| *id > 0).ok_or("object must be an object's id, or null for none")?),
                    };
                }
                ("relative", ModifierKind::Array(a)) => a.relative = vec3(value, "relative")?,
                ("constant", ModifierKind::Array(a)) => a.constant = vec3(value, "constant")?,
                ("type", _) => return Err("a modifier's type can't change; remove it and add another".to_owned()),
                (other, _) => return Err(format!("a {} modifier has no setting {other:?}", self.type_name())),
            }
        }
        *self = next;
        Ok(())
    }

    /// Runs this one modifier over `mesh`, with no other objects to use, so a boolean changes nothing.
    pub fn apply(&self, mesh: &EditMesh) -> Result<EditMesh, String> {
        self.apply_with(mesh, &|_| None)
    }

    /// Runs this one modifier over `mesh`, a boolean using the object `operands` gives it.
    pub fn apply_with(&self, mesh: &EditMesh, operands: Operands) -> Result<EditMesh, String> {
        match &self.kind {
            ModifierKind::Boolean(b) => match b.object.and_then(operands) {
                Some(other) => boolean_solids(mesh, &other, b.operation),
                None => Ok(mesh.clone()),
            },
            ModifierKind::Mirror(m) => mirror(mesh, m),
            ModifierKind::Array(a) => array(mesh, a),
            ModifierKind::Subdivision(d) => subdivision(mesh, d),
            ModifierKind::Solidify(d) => solidify(mesh, d),
        }
    }
}

/// The ids of the objects the stack's boolean modifiers that are on use, in order, each once.
pub fn operands(stack: &[Modifier]) -> Vec<u64> {
    let mut out = Vec::new();
    for m in stack.iter().filter(|m| m.enabled) {
        if let ModifierKind::Boolean(Boolean { object: Some(id), .. }) = m.kind
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

/// Runs the stack over `base` from the first modifier to the last, skipping those that are off, and answers the
/// result. `base` itself is left alone.
pub fn evaluate(base: &EditMesh, stack: &[Modifier]) -> Result<EditMesh, String> {
    evaluate_with(base, stack, &|_| None)
}

/// Runs the stack like [`evaluate`], its boolean modifiers using the objects `operands` gives them.
pub fn evaluate_with(base: &EditMesh, stack: &[Modifier], operands: Operands) -> Result<EditMesh, String> {
    let mut mesh = base.clone();
    for m in stack.iter().filter(|m| m.enabled) {
        mesh = m.apply_with(&mesh, operands).map_err(|e| format!("the {} modifier {:?} couldn't run: {e}", m.type_name(), m.name))?;
    }
    Ok(mesh)
}

/// The mesh with a reflected copy across each plane `settings` chooses. The copy's faces run the other way round,
/// so they face out on their side too. With `merge` on, vertices near a plane are put on it and both halves share
/// them, and a face lying in the plane isn't doubled. Edges that belong to no face are left out of the result.
pub fn mirror(mesh: &EditMesh, settings: &Mirror) -> Result<EditMesh, String> {
    let (mut points, mut faces) = mesh.to_polygons();
    for axis in (0..3).filter(|a| settings.axes[*a]) {
        let near = |p: Vec3| settings.merge && p[axis].abs() <= settings.distance;
        let count = points.len();
        let mut twin = Vec::with_capacity(count);
        for i in 0..count {
            let mut p = points[i];
            if near(p) {
                p[axis] = 0.0;
                points[i] = p;
                twin.push(i as u32);
            } else {
                p[axis] = -p[axis];
                twin.push(u32::try_from(points.len()).map_err(|_| "the mirrored mesh has too many points")?);
                points.push(p);
            }
        }
        let mut copies = Vec::with_capacity(faces.len());
        for face in &faces {
            let copy: Vec<u32> = face.iter().rev().filter_map(|&i| twin.get(i as usize).copied()).collect();
            if copy.len() == face.len() && !copy.iter().all(|i| face.contains(i)) {
                copies.push(copy);
            }
        }
        faces.extend(copies);
    }
    EditMesh::from_polygons(&points, &faces)
}

/// Three finite numbers no larger than a million either way, as `[x, y, z]`.
fn vec3(value: &Value, key: &str) -> Result<[f32; 3], String> {
    let bad = || format!("{key} must be three numbers, as [x, y, z]");
    let items = value.as_array().filter(|a| a.len() == 3).ok_or_else(bad)?;
    let mut out = [0.0; 3];
    for (slot, v) in out.iter_mut().zip(items) {
        *slot = v.as_f64().filter(|n| n.is_finite() && n.abs() <= 1e6).ok_or_else(bad)? as f32;
    }
    Ok(out)
}

/// The mesh repeated `settings.count` times, each copy shifted from the one before. With `merge` on, each vertex of
/// a copy that lies within `distance` of a vertex of the copy before is joined to it; a face that joining closes up
/// goes, and a face both copies share is kept once. Edges that belong to no face are left out of the result.
pub fn array(mesh: &EditMesh, settings: &Array) -> Result<EditMesh, String> {
    let (points, faces) = mesh.to_polygons();
    let count = settings.count.clamp(1, MAX_ARRAY_COUNT) as usize;
    if points.len().saturating_mul(count) > MAX_ARRAY_POINTS {
        return Err(format!("{count} copies of {} vertices is more than an array makes", points.len()));
    }
    let (lo, hi) = points.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let size = if points.is_empty() { Vec3::ZERO } else { hi - lo };
    let step = size * Vec3::from(settings.relative) + Vec3::from(settings.constant);

    let mut out_points: Vec<Vec3> = points.clone();
    let mut out_faces: Vec<Vec<u32>> = faces.clone();
    let mut seen: std::collections::HashSet<Vec<u32>> = faces.iter().map(|f| sorted(f)).collect();
    // Where each point of the copy before landed in the result.
    let mut before: Vec<u32> = (0..points.len() as u32).collect();
    for k in 1..count {
        let shift = step * k as f32;
        let grid = settings.merge.then(|| Grid::new(&before, &out_points, settings.distance));
        let mut here = Vec::with_capacity(points.len());
        for p in &points {
            let p = *p + shift;
            let joined = grid.as_ref().and_then(|g| g.nearest(p, &out_points));
            here.push(match joined {
                Some(i) => i,
                None => {
                    out_points.push(p);
                    (out_points.len() - 1) as u32
                }
            });
        }
        for face in &faces {
            let mut copy: Vec<u32> = face.iter().filter_map(|&i| here.get(i as usize).copied()).collect();
            copy.dedup();
            while copy.len() > 1 && copy.first() == copy.last() {
                copy.pop();
            }
            let mut unique = copy.clone();
            unique.sort_unstable();
            unique.dedup();
            if unique.len() == copy.len() && copy.len() >= 3 && seen.insert(unique) {
                out_faces.push(copy);
            }
        }
        before = here;
    }
    EditMesh::from_polygons(&out_points, &out_faces)
}

fn sorted(face: &[u32]) -> Vec<u32> {
    let mut v = face.to_vec();
    v.sort_unstable();
    v
}

/// The points of one copy, bucketed by cells `distance` wide, to find the one nearest a point quickly.
struct Grid {
    cell: f32,
    distance: f32,
    cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>>,
}

impl Grid {
    fn new(ids: &[u32], points: &[Vec3], distance: f32) -> Self {
        let cell = distance.max(1e-6);
        let mut cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>> = std::collections::HashMap::new();
        for &i in ids {
            if let Some(p) = points.get(i as usize) {
                cells.entry(key(*p, cell)).or_default().push(i);
            }
        }
        Self { cell, distance, cells }
    }

    /// The point within `distance` of `p` nearest to it, if any.
    fn nearest(&self, p: Vec3, points: &[Vec3]) -> Option<u32> {
        let (x, y, z) = key(p, self.cell);
        let mut best: Option<(f32, u32)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in self.cells.get(&(x + dx, y + dy, z + dz)).into_iter().flatten() {
                        let Some(q) = points.get(i as usize) else { continue };
                        let d = q.distance(p);
                        if d <= self.distance && best.is_none_or(|(b, _)| d < b) {
                            best = Some((d, i));
                        }
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }
}

fn key(p: Vec3, cell: f32) -> (i64, i64, i64) {
    let c = |v: f32| (f64::from(v) / f64::from(cell)).floor() as i64;
    (c(p.x), c(p.y), c(p.z))
}

/// The mesh smoothed `settings.level` times with Catmull-Clark. A mesh with no faces, and level 0, come back as they
/// are. Edges that belong to no face are left out of the result.
pub fn subdivision(mesh: &EditMesh, settings: &Subdivision) -> Result<EditMesh, String> {
    let (points, faces) = mesh.to_polygons();
    if settings.level == 0 || faces.is_empty() {
        return EditMesh::from_polygons(&points, &faces);
    }
    let cage = crate::PolyMesh {
        positions: points,
        face_sizes: faces.iter().map(|f| f.len() as u32).collect(),
        face_indices: faces.concat(),
        creases: Vec::new(),
    };
    let smooth = crate::subdivide(&cage, settings.level)?;
    let mut faces = Vec::with_capacity(smooth.face_sizes.len());
    let mut at = 0usize;
    for &size in &smooth.face_sizes {
        let face = smooth.face_indices.get(at..at + size as usize).ok_or("the smoothed mesh's faces run past its index list")?;
        faces.push(face.to_vec());
        at += size as usize;
    }
    EditMesh::from_polygons(&smooth.positions, &faces)
}

/// The surface given a thickness: the faces moved along the vertex normals to one side of the thickness, a reversed
/// copy moved to the other side, and, with `rim` on, a four-sided face along each open edge joining the two. Each
/// vertex moves along the average of its faces' normals, weighted by their area. Edges that belong to no face are
/// left out of the result.
pub fn solidify(mesh: &EditMesh, settings: &Solidify) -> Result<EditMesh, String> {
    let (points, faces) = mesh.to_polygons();
    let n = points.len();
    if n.saturating_mul(2) > MAX_ARRAY_POINTS {
        return Err(format!("{n} vertices is more than solidify thickens"));
    }
    let mut normals = vec![Vec3::ZERO; n];
    for face in &faces {
        let corner = |k: usize| points.get(face[k % face.len()] as usize).copied().unwrap_or(Vec3::ZERO);
        // Newell's sum: twice the face's area along its normal, right for faces that aren't quite flat.
        let mut normal = Vec3::ZERO;
        for k in 0..face.len() {
            let (a, b) = (corner(k), corner(k + 1));
            normal += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
        }
        for &v in face {
            if let Some(slot) = normals.get_mut(v as usize) {
                *slot += normal;
            }
        }
    }
    let out = settings.thickness * (1.0 + settings.offset) / 2.0;
    let back = settings.thickness * (settings.offset - 1.0) / 2.0;
    let mut shells: Vec<Vec3> = points.iter().zip(&normals).map(|(p, normal)| *p + normal.normalize_or_zero() * out).collect();
    shells.extend(points.iter().zip(&normals).map(|(p, normal)| *p + normal.normalize_or_zero() * back));
    let inner = |v: u32| v + n as u32;

    let mut result: Vec<Vec<u32>> = faces.clone();
    result.extend(faces.iter().map(|f| f.iter().rev().map(|&v| inner(v)).collect::<Vec<u32>>()));
    if settings.rim {
        let mut uses: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
        for face in &faces {
            for k in 0..face.len() {
                let (a, b) = (face[k], face[(k + 1) % face.len()]);
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        for face in &faces {
            for k in 0..face.len() {
                let (a, b) = (face[k], face[(k + 1) % face.len()]);
                if uses.get(&(a.min(b), a.max(b))) == Some(&1) {
                    result.push(vec![b, a, inner(a), inner(b)]);
                }
            }
        }
    }
    EditMesh::from_polygons(&shells, &result)
}
