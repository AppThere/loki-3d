//! What Edit mode selects: vertices, edges or faces of an [`EditMesh`], and how a selection of one kind reads as the
//! others.

use std::collections::HashSet;

use glam::{Mat4, Vec3};
use slotmap::{Key, KeyData};

use crate::{EdgeId, EditMesh, FaceId, VertId};

/// Which kind of element Edit mode picks and selects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ElementKind {
    #[default]
    Vertex,
    Edge,
    Face,
}

impl ElementKind {
    pub const ALL: [ElementKind; 3] = [ElementKind::Vertex, ElementKind::Edge, ElementKind::Face];

    /// The name commands use.
    pub fn name(self) -> &'static str {
        match self {
            ElementKind::Vertex => "vertex",
            ElementKind::Edge => "edge",
            ElementKind::Face => "face",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// One vertex, edge or face of an [`EditMesh`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Vertex(VertId),
    Edge(EdgeId),
    Face(FaceId),
}

impl Element {
    pub fn kind(self) -> ElementKind {
        match self {
            Element::Vertex(_) => ElementKind::Vertex,
            Element::Edge(_) => ElementKind::Edge,
            Element::Face(_) => ElementKind::Face,
        }
    }

    /// The element's id as a number, for the command interface. It is unique among elements of its kind in one mesh,
    /// and never reused there for another element.
    pub fn number(self) -> u64 {
        match self {
            Element::Vertex(v) => v.data().as_ffi(),
            Element::Edge(e) => e.data().as_ffi(),
            Element::Face(f) => f.data().as_ffi(),
        }
    }
}

/// A selection as every kind of element: the vertices, edges and faces it covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Covered {
    pub vertices: HashSet<VertId>,
    pub edges: HashSet<EdgeId>,
    pub faces: HashSet<FaceId>,
}

impl Covered {
    pub fn contains(&self, element: Element) -> bool {
        match element {
            Element::Vertex(v) => self.vertices.contains(&v),
            Element::Edge(e) => self.edges.contains(&e),
            Element::Face(f) => self.faces.contains(&f),
        }
    }

    /// The covered elements of one kind.
    pub fn of(&self, kind: ElementKind) -> Vec<Element> {
        match kind {
            ElementKind::Vertex => self.vertices.iter().map(|v| Element::Vertex(*v)).collect(),
            ElementKind::Edge => self.edges.iter().map(|e| Element::Edge(*e)).collect(),
            ElementKind::Face => self.faces.iter().map(|f| Element::Face(*f)).collect(),
        }
    }
}

impl EditMesh {
    /// Whether `element` is in the mesh.
    pub fn contains(&self, element: Element) -> bool {
        match element {
            Element::Vertex(v) => self.position(v).is_some(),
            Element::Edge(e) => self.edge_verts(e).is_some(),
            Element::Face(f) => self.face_len(f).is_some(),
        }
    }

    /// The element of `kind` numbered `number` (see [`Element::number`]), if the mesh has it.
    pub fn element(&self, kind: ElementKind, number: u64) -> Option<Element> {
        let data = KeyData::from_ffi(number);
        let element = match kind {
            ElementKind::Vertex => Element::Vertex(VertId::from(data)),
            ElementKind::Edge => Element::Edge(EdgeId::from(data)),
            ElementKind::Face => Element::Face(FaceId::from(data)),
        };
        self.contains(element).then_some(element)
    }

    /// Every element of `kind`.
    pub fn elements(&self, kind: ElementKind) -> Vec<Element> {
        match kind {
            ElementKind::Vertex => self.verts().map(Element::Vertex).collect(),
            ElementKind::Edge => self.edges().map(Element::Edge).collect(),
            ElementKind::Face => self.faces().map(Element::Face).collect(),
        }
    }

    /// What `selected` covers. The vertices are those of every selected element; an edge is covered when both its
    /// ends are, and a face when all its corners are, except that a selection of edges covers only the faces whose
    /// edges are all selected, so two edges that meet don't cover the triangle they fence in. Elements the mesh
    /// doesn't have are left out.
    pub fn cover(&self, selected: &[Element]) -> Covered {
        let mut out = Covered::default();
        let mut picked_edges = HashSet::new();
        for &element in selected {
            match element {
                Element::Vertex(v) => {
                    if self.position(v).is_some() {
                        out.vertices.insert(v);
                    }
                }
                Element::Edge(e) => {
                    if let Some(ends) = self.edge_verts(e) {
                        out.vertices.extend(ends);
                        picked_edges.insert(e);
                    }
                }
                Element::Face(f) => {
                    if self.face_len(f).is_some() {
                        out.vertices.extend(self.face_verts(f));
                        out.edges.extend(self.face_edges(f));
                        out.faces.insert(f);
                        picked_edges.extend(self.face_edges(f));
                    }
                }
            }
        }
        let by_edges = selected.iter().all(|e| e.kind() == ElementKind::Edge);
        for e in self.edges() {
            if self.edge_verts(e).is_some_and(|ends| ends.iter().all(|v| out.vertices.contains(v))) && (!by_edges || picked_edges.contains(&e)) {
                out.edges.insert(e);
            }
        }
        for f in self.faces() {
            let whole = if by_edges {
                self.face_edges(f).iter().all(|e| picked_edges.contains(e))
            } else {
                self.face_verts(f).iter().all(|v| out.vertices.contains(v))
            };
            if whole {
                out.faces.insert(f);
            }
        }
        out
    }

    /// The middle of what `selected` covers, as the mean of its vertices; `None` when it covers none.
    pub fn selection_centre(&self, selected: &[Element]) -> Option<Vec3> {
        let points: Vec<Vec3> = self.cover(selected).vertices.iter().filter_map(|v| self.position(*v)).collect();
        (!points.is_empty()).then(|| points.iter().sum::<Vec3>() / points.len() as f32)
    }

    /// Moves every vertex `selected` covers by `transform`, in the mesh's own space, and answers how many moved.
    /// When any of them would land on a point that isn't a number, none moves.
    pub fn transform_selected(&mut self, selected: &[Element], transform: Mat4) -> Result<usize, String> {
        let moved: Vec<(VertId, Vec3)> =
            self.cover(selected).vertices.iter().filter_map(|v| Some((*v, transform.transform_point3(self.position(*v)?)))).collect();
        if moved.iter().any(|(_, p)| !p.is_finite()) {
            return Err("that would send the selection out of reach".to_owned());
        }
        for (v, p) in &moved {
            self.set_position(*v, *p)?;
        }
        Ok(moved.len())
    }
}
