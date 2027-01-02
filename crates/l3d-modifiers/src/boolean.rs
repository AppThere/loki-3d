//! Boolean operations on closed surfaces: the part of one solid outside another, the two together, or the part they
//! share. Each solid is held as a binary space partitioning tree of its polygons, the way Thibault and Naylor set
//! out in "Set operations on polyhedra using binary space partitioning trees" (SIGGRAPH 1987): each node splits
//! space by the plane of one of its polygons, so a tree can cut away the parts of another solid's polygons that lie
//! inside it. The trees here live in one list each and are walked with work lists rather than by recursion, so a deep
//! tree can't run out of stack.

use glam::Vec3;
use l3d_mesh::EditMesh;
use std::collections::{HashMap, HashSet};

/// The most triangles the two solids may have between them. The work grows with the product of the two counts, and
/// at this many a cut takes a few seconds, so a larger mesh is refused rather than left to stall the app.
pub const MAX_BOOLEAN_TRIANGLES: usize = 10_000;
/// The most pieces a boolean may cut the two solids into before it gives up.
const MAX_PIECES: usize = 1 << 21;

/// Which part of the two solids a boolean keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operation {
    /// The first solid with the second cut out of it.
    #[default]
    Difference,
    /// Both solids as one.
    Union,
    /// Only the space both solids fill.
    Intersect,
}

impl Operation {
    /// The name the commands use for it.
    pub fn name(self) -> &'static str {
        match self {
            Operation::Difference => "difference",
            Operation::Union => "union",
            Operation::Intersect => "intersect",
        }
    }

    /// The operation with the name the commands use, if there is one.
    pub fn from_name(name: &str) -> Option<Self> {
        [Operation::Difference, Operation::Union, Operation::Intersect].into_iter().find(|o| o.name() == name)
    }
}

#[derive(Clone, Copy, Debug)]
struct Plane {
    normal: Vec3,
    w: f32,
}

impl Plane {
    /// The plane of a polygon, from Newell's sum so a polygon that isn't quite flat still gets its best plane; none for
    /// a polygon with no area.
    fn of(points: &[Vec3]) -> Option<Self> {
        if points.len() < 3 {
            return None;
        }
        let mut sum = Vec3::ZERO;
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            sum += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
        }
        let length = sum.length();
        if !(length.is_finite() && length > f32::MIN_POSITIVE) {
            return None;
        }
        let normal = sum / length;
        let centre = points.iter().copied().sum::<Vec3>() / points.len() as f32;
        Some(Self { normal, w: normal.dot(centre) })
    }

    fn flip(&mut self) {
        self.normal = -self.normal;
        self.w = -self.w;
    }
}

#[derive(Clone, Debug)]
struct Polygon {
    points: Vec<Vec3>,
    plane: Plane,
}

impl Polygon {
    fn new(points: Vec<Vec3>) -> Option<Self> {
        if points.len() < 3 || points.iter().any(|p| !p.is_finite()) {
            return None;
        }
        Plane::of(&points).map(|plane| Self { points, plane })
    }

    fn flip(&mut self) {
        self.points.reverse();
        self.plane.flip();
    }
}

/// A polygon's pieces on each side of a plane, and the polygons lying in it sorted by which way they face.
#[derive(Default)]
struct Sorted {
    coplanar_front: Vec<Polygon>,
    coplanar_back: Vec<Polygon>,
    front: Vec<Polygon>,
    back: Vec<Polygon>,
}

const ON: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;
const ACROSS: u8 = 3;

/// Sorts `polygon` by `plane`, cutting it in two when it crosses the plane. Points within `epsilon` of the plane
/// count as on it.
fn split(plane: &Plane, polygon: Polygon, epsilon: f32, out: &mut Sorted) {
    let mut sides = Vec::with_capacity(polygon.points.len());
    let mut whole = ON;
    for p in &polygon.points {
        let t = plane.normal.dot(*p) - plane.w;
        let side = if t < -epsilon {
            BACK
        } else if t > epsilon {
            FRONT
        } else {
            ON
        };
        whole |= side;
        sides.push(side);
    }
    match whole {
        ON if plane.normal.dot(polygon.plane.normal) > 0.0 => out.coplanar_front.push(polygon),
        ON => out.coplanar_back.push(polygon),
        FRONT => out.front.push(polygon),
        BACK => out.back.push(polygon),
        _ => {
            let n = polygon.points.len();
            let (mut front, mut back) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b) = (polygon.points[i], polygon.points[j]);
                if sides[i] != BACK {
                    front.push(a);
                }
                if sides[i] != FRONT {
                    back.push(a);
                }
                if sides[i] | sides[j] == ACROSS {
                    let t = (plane.w - plane.normal.dot(a)) / plane.normal.dot(b - a);
                    let cut = a.lerp(b, t);
                    front.push(cut);
                    back.push(cut);
                }
            }
            // The pieces keep the polygon's own plane, so they stay on it when later planes sort them.
            if front.len() >= 3 {
                out.front.push(Polygon { points: front, plane: polygon.plane });
            }
            if back.len() >= 3 {
                out.back.push(Polygon { points: back, plane: polygon.plane });
            }
        }
    }
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<usize>,
    back: Option<usize>,
    polygons: Vec<Polygon>,
}

/// A solid as a tree of planes: the front of each node's plane is outside the solid's part there, the back inside.
struct Tree {
    nodes: Vec<Node>,
    epsilon: f32,
    /// The box around the solid's polygons, grown by `epsilon`: a polygon wholly outside it is wholly outside the
    /// solid, so clipping can settle it without walking the tree.
    bounds: (Vec3, Vec3),
    /// Whether the tree was turned inside out, so that outside the box is inside.
    inverted: bool,
}

impl Tree {
    fn new(polygons: Vec<Polygon>, epsilon: f32) -> Result<Self, String> {
        let (lo, hi) = bounds(&polygons);
        let grow = Vec3::splat(epsilon);
        let mut tree = Self { nodes: vec![Node::default()], epsilon, bounds: (lo - grow, hi + grow), inverted: false };
        tree.build(polygons)?;
        Ok(tree)
    }

    /// Adds `polygons` to the tree, each where the planes above it sort it.
    fn build(&mut self, polygons: Vec<Polygon>) -> Result<(), String> {
        let mut work = vec![(0, polygons)];
        while let Some((at, polygons)) = work.pop() {
            let Some(first) = polygons.first() else { continue };
            let Some(node) = self.nodes.get_mut(at) else { continue };
            let plane = *node.plane.get_or_insert(first.plane);
            let mut sorted = Sorted::default();
            for p in polygons {
                split(&plane, p, self.epsilon, &mut sorted);
            }
            node.polygons.append(&mut sorted.coplanar_front);
            node.polygons.append(&mut sorted.coplanar_back);
            if !sorted.front.is_empty() {
                work.push((self.child(at, true), sorted.front));
            }
            if !sorted.back.is_empty() {
                work.push((self.child(at, false), sorted.back));
            }
            if self.nodes.len() > MAX_PIECES {
                return Err("the two shapes cut each other into too many pieces".to_owned());
            }
        }
        Ok(())
    }

    /// The node in front of or behind node `at`, made if it isn't there yet.
    fn child(&mut self, at: usize, front: bool) -> usize {
        let next = self.nodes.len();
        let Some(node) = self.nodes.get_mut(at) else { return at };
        let slot = if front { &mut node.front } else { &mut node.back };
        match *slot {
            Some(child) => child,
            None => {
                *slot = Some(next);
                self.nodes.push(Node::default());
                next
            }
        }
    }

    /// The parts of `polygons` outside this solid.
    fn clip(&self, polygons: Vec<Polygon>) -> Vec<Polygon> {
        let mut kept = Vec::new();
        let (near, far): (Vec<Polygon>, Vec<Polygon>) = polygons.into_iter().partition(|p| {
            let (lo, hi) = bounds(std::slice::from_ref(p));
            lo.cmple(self.bounds.1).all() && hi.cmpge(self.bounds.0).all()
        });
        if !self.inverted {
            kept.extend(far);
        }
        let mut work = vec![(0, near)];
        while let Some((at, polygons)) = work.pop() {
            let Some(node) = self.nodes.get(at) else { continue };
            let Some(plane) = node.plane else {
                kept.extend(polygons);
                continue;
            };
            let mut sorted = Sorted::default();
            for p in polygons {
                split(&plane, p, self.epsilon, &mut sorted);
            }
            let mut front = sorted.front;
            front.append(&mut sorted.coplanar_front);
            let mut back = sorted.back;
            back.append(&mut sorted.coplanar_back);
            match node.front {
                Some(child) => work.push((child, front)),
                None => kept.extend(front),
            }
            // Behind a plane with nothing further down is inside the solid, so what lies there goes.
            if let Some(child) = node.back {
                work.push((child, back));
            }
        }
        kept
    }

    /// Cuts away the parts of this tree's polygons that lie inside `other`.
    fn clip_to(&mut self, other: &Tree) {
        for node in &mut self.nodes {
            let polygons = std::mem::take(&mut node.polygons);
            node.polygons = other.clip(polygons);
        }
    }

    /// Turns the solid inside out: what was inside is outside.
    fn invert(&mut self) {
        for node in &mut self.nodes {
            node.polygons.iter_mut().for_each(Polygon::flip);
            if let Some(plane) = &mut node.plane {
                plane.flip();
            }
            std::mem::swap(&mut node.front, &mut node.back);
        }
        self.inverted = !self.inverted;
    }

    fn polygons(&self) -> Vec<Polygon> {
        self.nodes.iter().flat_map(|n| n.polygons.iter().cloned()).collect()
    }
}

/// The box around `polygons`' points.
fn bounds(polygons: &[Polygon]) -> (Vec3, Vec3) {
    polygons.iter().flat_map(|p| &p.points).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

/// `operation` on the solid `mesh` and the solid `other`, given as triangles in `mesh`'s own space. Both should be
/// closed surfaces facing out; where one isn't, the result follows the faces it has. The result is cut into the
/// pieces the planes made, with its points joined where they meet.
pub fn boolean_solids(mesh: &EditMesh, other: &[[Vec3; 3]], operation: Operation) -> Result<EditMesh, String> {
    let (triangles, _) = mesh.to_tri_mesh();
    let count = triangles.triangle_count();
    if count.saturating_add(other.len()) > MAX_BOOLEAN_TRIANGLES {
        return Err(format!("the two shapes have more than {MAX_BOOLEAN_TRIANGLES} triangles between them, too many to cut"));
    }
    let corner = |i: u32| triangles.positions.get(i as usize).copied().unwrap_or(Vec3::NAN);
    let a: Vec<Polygon> =
        triangles.indices.as_chunks::<3>().0.iter().filter_map(|&[i, j, k]| Polygon::new(vec![corner(i), corner(j), corner(k)])).collect();
    let b: Vec<Polygon> = other.iter().filter_map(|t| Polygon::new(t.to_vec())).collect();
    let ((a_lo, a_hi), (b_lo, b_hi)) = (bounds(&a), bounds(&b));
    let (lo, hi) = (a_lo.min(b_lo), a_hi.max(b_hi));
    let epsilon = (hi - lo).length().max(1e-3) * 1e-5;
    match (a.is_empty(), b.is_empty(), operation) {
        (true, _, Operation::Union) => return solid_mesh(b, epsilon),
        (true, _, _) | (_, true, Operation::Difference | Operation::Union) => return Ok(mesh.clone()),
        (_, true, Operation::Intersect) => return Ok(EditMesh::new()),
        _ => {}
    }
    let (mut a, mut b) = (Tree::new(a, epsilon)?, Tree::new(b, epsilon)?);
    match operation {
        Operation::Union => {
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            a.build(b.polygons())?;
        }
        Operation::Difference => {
            a.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            b.invert();
            b.clip_to(&a);
            b.invert();
            a.build(b.polygons())?;
            a.invert();
        }
        Operation::Intersect => {
            a.invert();
            b.clip_to(&a);
            b.invert();
            a.clip_to(&b);
            b.clip_to(&a);
            a.build(b.polygons())?;
            a.invert();
        }
    }
    solid_mesh(a.polygons(), epsilon)
}

/// The polygons as a mesh, joining points within `epsilon` of each other and leaving out pieces that joining
/// squashed flat or that repeat one already there.
fn solid_mesh(polygons: Vec<Polygon>, epsilon: f32) -> Result<EditMesh, String> {
    let cell = epsilon * 4.0;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut points: Vec<Vec3> = Vec::new();
    let mut cells: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut seen: HashSet<Vec<u32>> = HashSet::new();
    for polygon in polygons {
        let mut face: Vec<u32> = Vec::with_capacity(polygon.points.len());
        for p in polygon.points {
            let (x, y, z) = key(p);
            let near = (-1..=1)
                .flat_map(|dx| (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| (x + dx, y + dy, z + dz))))
                .flat_map(|k| cells.get(&k).into_iter().flatten().copied())
                .find(|&i| points.get(i as usize).is_some_and(|q| q.distance(p) <= cell));
            let index = match near {
                Some(i) => i,
                None => {
                    let i = u32::try_from(points.len()).map_err(|_| "the result has too many points")?;
                    points.push(p);
                    cells.entry((x, y, z)).or_default().push(i);
                    i
                }
            };
            if face.last() != Some(&index) {
                face.push(index);
            }
        }
        while face.len() > 1 && face.first() == face.last() {
            face.pop();
        }
        let distinct: HashSet<u32> = face.iter().copied().collect();
        if face.len() < 3 || distinct.len() != face.len() {
            continue;
        }
        let corners: Vec<Vec3> = face.iter().filter_map(|&i| points.get(i as usize).copied()).collect();
        if Plane::of(&corners).is_none() {
            continue;
        }
        let mut sorted = face.clone();
        sorted.sort_unstable();
        if seen.insert(sorted) {
            faces.push(face);
        }
        if faces.len() > MAX_PIECES {
            return Err("the result has too many pieces".to_owned());
        }
    }
    EditMesh::from_polygons(&points, &faces)
}
