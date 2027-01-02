//! Edit mode: the mesh object being edited, which of its vertices, edges or faces are selected, and the kind the
//! pointer picks.
//!
//! Entering Edit mode opens the active mesh object's polygons. A mesh read from a file has only triangles, split
//! wherever its normals or texture coordinates change, so it is opened with those splits joined, and the document
//! keeps its triangles until a tool changes the mesh. Selecting elements, like selecting objects, is not a change to
//! the document, so it makes no undo step.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use l3d_core::{Id, ObjectKind};
use l3d_core::{Mat4, Vec2, Vec3};
use l3d_mesh::{EdgeId, EditMesh, Element, ElementKind, FaceId, TriMesh, VertId};
use l3d_render::{EditOverlay, OrbitCamera, Ray, screen_projection};
use serde_json::{Value, json};

use crate::{Mode, Session};

/// The mesh object Edit mode is working on.
#[derive(Clone, Debug)]
pub(crate) struct EditState {
    pub(crate) object: Id,
    /// The object's polygons, shared with the document when it has them.
    pub(crate) mesh: Arc<EditMesh>,
    /// The triangles the document drew the object with when `mesh` was opened, to tell when an undo or a tool has
    /// replaced them.
    pub(crate) triangles: Arc<TriMesh>,
    /// The selected elements, the active one last.
    pub(crate) selected: Vec<Element>,
}

impl Session {
    /// Why Edit mode can't start now, if it can't: it needs an active mesh object.
    pub(crate) fn can_edit(&self) -> Result<(), String> {
        let id = self.selection.last().ok_or("select a mesh object to edit it")?;
        let is_mesh = self.scene.get(*id).is_some_and(|o| o.kind == ObjectKind::Mesh) && self.meshes.contains_key(id);
        if is_mesh { Ok(()) } else { Err("only a mesh object can be edited".to_owned()) }
    }

    /// Enters Edit mode on the active object, keeping the element selection when it is already being edited.
    pub(crate) fn enter_edit(&mut self) -> Result<Value, String> {
        self.can_edit()?;
        let id = *self.selection.last().ok_or("select a mesh object to edit it")?;
        if self.edit.as_ref().is_none_or(|e| e.object != id) {
            let (mesh, triangles) = self.open_polygons(id)?;
            self.edit = Some(EditState { object: id, mesh, triangles, selected: Vec::new() });
        }
        self.mode = Mode::Edit;
        Ok(self.edit_json())
    }

    /// The polygons to edit object `id` with, and the triangles they stand for: its own polygons, or its triangles
    /// with their splits joined when it has none.
    fn open_polygons(&self, id: Id) -> Result<(Arc<EditMesh>, Arc<TriMesh>), String> {
        let triangles = self.meshes.get(&id).ok_or("only a mesh object can be edited")?;
        let mesh = match self.polygons.get(&id) {
            Some(p) => Arc::clone(p),
            None => Arc::new(EditMesh::from_tri_mesh_welded(triangles)?.0),
        };
        Ok((mesh, Arc::clone(triangles)))
    }

    /// Keeps Edit mode in step with the document after a change: it ends when the edited object is gone or no longer
    /// the active one, and follows the object's polygons when an undo or a tool replaced them, dropping selected
    /// elements they no longer have.
    pub(crate) fn settle_edit(&mut self) {
        if self.mode != Mode::Edit {
            self.edit = None;
            return;
        }
        let Some(edit) = &mut self.edit else {
            self.mode = Mode::Object;
            return;
        };
        if self.selection.last() != Some(&edit.object) || !self.meshes.contains_key(&edit.object) {
            self.edit = None;
            self.mode = Mode::Object;
            return;
        }
        let object = edit.object;
        if self.meshes.get(&object).is_some_and(|t| Arc::ptr_eq(t, &edit.triangles)) {
            return;
        }
        match self.open_polygons(object) {
            Ok((mesh, triangles)) => {
                if let Some(edit) = &mut self.edit {
                    edit.selected.retain(|e| mesh.contains(*e));
                    (edit.mesh, edit.triangles) = (mesh, triangles);
                }
            }
            Err(_) => {
                self.edit = None;
                self.mode = Mode::Object;
            }
        }
    }

    /// Why an Edit mode command can't run now, if it can't.
    pub(crate) fn editing(&self) -> Result<&EditState, String> {
        self.edit.as_ref().filter(|_| self.mode == Mode::Edit).ok_or_else(|| "this works in Edit mode".to_owned())
    }

    /// Picks which kind of element the pointer selects. The selection becomes what it covers of that kind, so the
    /// same part of the mesh stays selected.
    pub(crate) fn set_element_kind(&mut self, kind: ElementKind) -> Result<Value, String> {
        self.element_kind = kind;
        if let Some(edit) = &mut self.edit {
            edit.selected = edit.mesh.cover(&edit.selected).of(kind);
            edit.selected.sort_by_key(|e| e.number());
        }
        Ok(self.edit_json())
    }

    /// Selects `elements`, in place of the selection or, with `extend`, added to it (one already selected moves to
    /// the end, becoming the active one).
    pub(crate) fn select_elements(&mut self, elements: &[Element], extend: bool) {
        let Some(edit) = &mut self.edit else { return };
        if !extend {
            edit.selected.clear();
        }
        for e in elements {
            edit.selected.retain(|s| s != e);
            edit.selected.push(*e);
        }
    }

    /// Selects what a click in Edit mode picked, as a click on objects does: the element alone, or with `extend`
    /// added (or taken out when it is already the active one). A click on empty space selects nothing, unless it
    /// extends. A pick made on a mesh that has since been replaced is dropped.
    pub(crate) fn apply_element_pick(&mut self, element: Option<Element>, mesh: usize, extend: bool) {
        let Some(edit) = &mut self.edit else { return };
        if Arc::as_ptr(&edit.mesh) as usize != mesh {
            return;
        }
        match (element, extend) {
            (Some(e), true) if edit.selected.last() == Some(&e) => edit.selected.retain(|s| *s != e),
            (Some(e), extend) => {
                if !extend {
                    edit.selected.clear();
                }
                edit.selected.retain(|s| *s != e);
                edit.selected.push(e);
            }
            (None, false) => edit.selected.clear(),
            (None, true) => {}
        }
    }

    /// Every element of the kind the pointer picks, or none.
    pub(crate) fn select_all_elements(&mut self, all: bool) {
        let kind = self.element_kind;
        if let Some(edit) = &mut self.edit {
            edit.selected = if all { edit.mesh.elements(kind) } else { Vec::new() };
        }
    }

    /// The numbers in `ids` as elements of the kind the pointer picks, or which one the edited mesh doesn't have.
    pub(crate) fn elements_by_number(&self, ids: &Value) -> Result<Vec<Element>, String> {
        let edit = self.editing()?;
        let kind = self.element_kind;
        ids.as_array()
            .ok_or("\"ids\" must be an array of element ids")?
            .iter()
            .map(|n| {
                let n = n.as_u64().ok_or("each id must be a whole number")?;
                edit.mesh.element(kind, n).ok_or_else(|| format!("the mesh has no {} {n}", kind.name()))
            })
            .collect()
    }

    /// What the views draw of Edit mode: the edited mesh where the object is, and its selection.
    pub(crate) fn edit_overlay(&self) -> Option<EditOverlay> {
        let edit = self.editing().ok()?;
        let model = self.scene.world_matrix(edit.object)?;
        Some(EditOverlay { object: edit.object.get(), mesh: Arc::clone(&edit.mesh), model, kind: self.element_kind, selected: edit.selected.clone() })
    }

    /// Why the selected elements can't be moved now, if they can't.
    pub(crate) fn can_transform_elements(&self) -> Result<(), String> {
        if self.editing()?.selected.is_empty() { Err("select vertices, edges or faces first".to_owned()) } else { Ok(()) }
    }

    /// Moves what the selected elements cover by `world`, a change made in the world's space, as a change to the
    /// document. The mesh keeps its polygons from then on. A mesh read from a file is written from these polygons
    /// from then on too, in place of the file's own copy.
    pub(crate) fn transform_elements(&mut self, world: impl FnOnce(Mat4) -> Mat4) -> Result<Value, String> {
        self.can_transform_elements()?;
        let overlay = self.edit_overlay().ok_or("this works in Edit mode")?;
        let frame = overlay.frame().ok_or("select vertices, edges or faces first")?;
        let mesh = overlay.moved(world(frame))?;
        self.set_polygons(self.editing()?.object, mesh);
        Ok(self.edit_json())
    }

    /// Why the selection can't be extruded or inset now, if it can't: those tools work on the faces it covers.
    pub(crate) fn can_change_faces(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.cover(&edit.selected).faces.is_empty() {
            Err("select faces first; extrude and inset work on faces only for now".to_owned())
        } else {
            Ok(())
        }
    }

    /// The faces the selection covers, in id order, a copy of the mesh to change, and the object's world matrix.
    fn faces_to_change(&self) -> Result<(Id, Vec<FaceId>, EditMesh, Mat4), String> {
        self.can_change_faces()?;
        let edit = self.editing()?;
        let model = self.scene.world_matrix(edit.object).ok_or("this works in Edit mode")?;
        let mut faces: Vec<FaceId> = edit.mesh.cover(&edit.selected).faces.into_iter().collect();
        faces.sort_by_key(|f| Element::Face(*f).number());
        Ok((edit.object, faces, EditMesh::clone(&edit.mesh), model))
    }

    /// Keeps a tool's changed mesh as a change to the document and selects what covers `faces`, of the kind the
    /// pointer picks, so the handles work on them next.
    fn keep_changed_faces(&mut self, object: Id, mesh: EditMesh, faces: &[FaceId]) -> Value {
        let faces: Vec<Element> = faces.iter().map(|f| Element::Face(*f)).collect();
        self.keep_changed(object, mesh, &faces)
    }

    /// Keeps a tool's changed mesh as a change to the document and selects what covers `elements`, of the kind the
    /// pointer picks.
    fn keep_changed(&mut self, object: Id, mesh: EditMesh, elements: &[Element]) -> Value {
        let mut selected = mesh.cover(elements).of(self.element_kind);
        selected.sort_by_key(|e| e.number());
        self.set_polygons(object, mesh);
        if let Some(edit) = &mut self.edit {
            edit.selected = selected;
        }
        self.edit_json()
    }

    /// Extrudes the faces the selection covers as one region and moves them `distance` metres out along the way the
    /// region faces in the world, or as far as their edges are long on average when `distance` is `None`. The moved
    /// faces become the selection, so the handles pull them further.
    pub(crate) fn extrude(&mut self, distance: Option<f32>) -> Result<Value, String> {
        let (object, faces, mut mesh, model) = self.faces_to_change()?;
        let out = l3d_ops::extrude_faces(&mut mesh, &faces)?;
        let inverse = model.inverse();
        let way = inverse.transpose().transform_vector3(out.normal).try_normalize().ok_or(FLAT)?;
        let distance = distance.unwrap_or_else(|| mean_edge(&mesh, &out.faces, model));
        let by = inverse.transform_vector3(way * distance);
        if !by.is_finite() {
            return Err(FLAT.to_owned());
        }
        let moved: Vec<Element> = out.faces.iter().map(|f| Element::Face(*f)).collect();
        mesh.transform_selected(&moved, Mat4::from_translation(by))?;
        Ok(self.keep_changed_faces(object, mesh, &out.faces))
    }

    /// Insets the faces the selection covers as one region by `thickness` metres, or a quarter of their edges'
    /// average length when `thickness` is `None`. The smaller faces inside become the selection. On an object scaled
    /// unevenly, the rim is even in the object's own space, as wide as `thickness` is at the object's average scale.
    pub(crate) fn inset(&mut self, thickness: Option<f32>) -> Result<Value, String> {
        let (object, faces, mut mesh, model) = self.faces_to_change()?;
        let thickness = thickness.unwrap_or_else(|| mean_edge(&mesh, &faces, model) / 4.0);
        let (axes, _, _) = model.to_scale_rotation_translation();
        let scale = (axes.x.abs() + axes.y.abs() + axes.z.abs()) / 3.0;
        let local = thickness / scale;
        if !local.is_finite() || scale <= f32::EPSILON {
            return Err(FLAT.to_owned());
        }
        let out = l3d_ops::inset_faces(&mut mesh, &faces, local)?;
        Ok(self.keep_changed_faces(object, mesh, &out.faces))
    }

    /// Why the selection can't be loop cut now, if it can't: the cut starts from one selected edge.
    pub(crate) fn can_loop_cut(&self) -> Result<EdgeId, String> {
        match self.editing()?.selected.as_slice() {
            [Element::Edge(e)] => Ok(*e),
            _ => Err("select one edge; the loop cut runs round the ring of four-sided faces it crosses".to_owned()),
        }
    }

    /// Cuts the ring of four-sided faces that crosses the selected edge into `cuts` + 1 even strips. The new edges
    /// round the ring become the selection, as what covers them of the kind the pointer picks.
    pub(crate) fn loop_cut(&mut self, cuts: u32) -> Result<Value, String> {
        let edge = self.can_loop_cut()?;
        let edit = self.editing()?;
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let out = l3d_ops::loop_cut(&mut mesh, edge, cuts)?;
        let ring: Vec<Element> = out.edges.iter().map(|e| Element::Edge(*e)).collect();
        Ok(self.keep_changed(object, mesh, &ring))
    }

    /// Why the selection can't be bevelled now, if it can't: bevel works on the edges the selection covers.
    pub(crate) fn can_bevel(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.cover(&edit.selected).edges.is_empty() {
            Err("select edges or faces first; bevel works on the edges they cover".to_owned())
        } else {
            Ok(())
        }
    }

    /// Bevels the edges the selection covers, cutting each off with a new face `width` metres across, or a tenth of
    /// their average length when `width` is `None`. The new faces become the selection. On an object scaled unevenly,
    /// the width is even in the object's own space, as wide as `width` is at the object's average scale.
    pub(crate) fn bevel(&mut self, width: Option<f32>) -> Result<Value, String> {
        self.can_bevel()?;
        let edit = self.editing()?;
        let model = self.scene.world_matrix(edit.object).ok_or("this works in Edit mode")?;
        let mut edges: Vec<EdgeId> = edit.mesh.cover(&edit.selected).edges.into_iter().collect();
        edges.sort_by_key(|e| Element::Edge(*e).number());
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let width = width.unwrap_or_else(|| {
            let lengths: Vec<f32> = edges
                .iter()
                .filter_map(|e| {
                    let [a, b] = mesh.edge_verts(*e)?;
                    Some(model.transform_point3(mesh.position(a)?).distance(model.transform_point3(mesh.position(b)?)))
                })
                .collect();
            lengths.iter().sum::<f32>() / lengths.len().max(1) as f32 / 10.0
        });
        let (axes, _, _) = model.to_scale_rotation_translation();
        let scale = (axes.x.abs() + axes.y.abs() + axes.z.abs()) / 3.0;
        let local = width / scale;
        if !local.is_finite() || scale <= f32::EPSILON {
            return Err(FLAT.to_owned());
        }
        let out = l3d_ops::bevel_edges(&mut mesh, &edges, local)?;
        let faces: Vec<FaceId> = out.faces.iter().chain(&out.corners).copied().collect();
        Ok(self.keep_changed_faces(object, mesh, &faces))
    }

    /// Cuts the faces facing a view seen through `camera`, `width` by `height` pixels, along the straight line drawn
    /// across it from pixel `from` to pixel `to`: only the selected faces when the selection covers any, otherwise
    /// every face turned toward the view. The new edges become the selection.
    pub(crate) fn knife(&mut self, camera: &OrbitCamera, width: u32, height: u32, from: Vec2, to: Vec2) -> Result<Value, String> {
        let edit = self.editing()?;
        let model = self.scene.world_matrix(edit.object).ok_or("this works in Edit mode")?;
        let (a, b) = (Ray::through(camera, width, height, from.x, from.y), Ray::through(camera, width, height, to.x, to.y));
        let (Some(a), Some(b)) = (a, b) else { return Err("the view has no area".to_owned()) };
        let span = to - from;
        if span.length() < 1.0 {
            return Err("draw a line across the view to cut along".to_owned());
        }
        // Both rays lie in the cutting plane, which meets the view along the drawn line.
        let normal = a.direction.cross(b.origin + b.direction - a.origin);
        let inverse = model.inverse();
        let (origin, normal) = (inverse.transform_point3(a.origin), model.transpose().transform_vector3(normal));
        if !origin.is_finite() || !normal.is_finite() {
            return Err(FLAT.to_owned());
        }
        let to_screen = screen_projection(camera, width, height);
        // Whether a point of the mesh falls on the drawn line, not just on its continuation past either end.
        let on_line = |p: Vec3| {
            to_screen(model.transform_point3(p)).is_some_and(|s| {
                let along = (s - from).dot(span) / span.length_squared();
                (-1e-3..=1.0 + 1e-3).contains(&along)
            })
        };
        let faces_view = |f: FaceId| {
            let (Some(center), Some(n)) = (edit.mesh.face_center(f), edit.mesh.face_normal(f)) else { return false };
            let (center, n) = (model.transform_point3(center), inverse.transpose().transform_vector3(n));
            to_screen(center).and_then(|s| Ray::through(camera, width, height, s.x, s.y)).is_some_and(|ray| ray.direction.dot(n) < 0.0)
        };
        let covered = edit.mesh.cover(&edit.selected).faces;
        let mut faces: Vec<FaceId> =
            if covered.is_empty() { edit.mesh.faces().filter(|f| faces_view(*f)).collect() } else { covered.into_iter().collect() };
        faces.sort_by_key(|f| Element::Face(*f).number());
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let out = l3d_ops::knife(&mut mesh, &faces, origin, normal, &on_line)?;
        let cut: Vec<Element> = out.edges.iter().map(|e| Element::Edge(*e)).collect();
        Ok(self.keep_changed(object, mesh, &cut))
    }

    /// Why the selection can't be merged at its centre now, if it can't: merging needs two vertices or more.
    pub(crate) fn can_merge_at_centre(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.cover(&edit.selected).vertices.len() < 2 { Err("select two vertices or more to merge".to_owned()) } else { Ok(()) }
    }

    /// Merges every vertex the selection covers into one at their centre, and selects it.
    pub(crate) fn merge_at_centre(&mut self) -> Result<Value, String> {
        self.can_merge_at_centre()?;
        let edit = self.editing()?;
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let mut verts: Vec<VertId> = mesh.cover(&edit.selected).vertices.into_iter().collect();
        verts.sort_by_key(|v| Element::Vertex(*v).number());
        let centre = verts.iter().filter_map(|v| mesh.position(*v)).sum::<Vec3>() / verts.len() as f32;
        let out = l3d_ops::merge_verts(&mut mesh, &[verts], &[centre])?;
        Ok(self.keep_merged(object, mesh, out))
    }

    /// Why nothing can be merged by distance now, if it can't: the mesh needs two vertices or more.
    pub(crate) fn can_merge_by_distance(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.vert_count() < 2 { Err("the mesh has nothing to merge".to_owned()) } else { Ok(()) }
    }

    /// Merges the vertices the selection covers, or every vertex when nothing is selected, that lie within
    /// `distance` metres of each other in the world, each cluster at its centre, and selects what they became.
    pub(crate) fn merge_by_distance(&mut self, distance: f32) -> Result<Value, String> {
        self.can_merge_by_distance()?;
        let edit = self.editing()?;
        let model = self.scene.world_matrix(edit.object).ok_or("this works in Edit mode")?;
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let mut verts: Vec<VertId> =
            if edit.selected.is_empty() { mesh.verts().collect() } else { mesh.cover(&edit.selected).vertices.into_iter().collect() };
        verts.sort_by_key(|v| Element::Vertex(*v).number());
        let (groups, centres) = l3d_ops::groups_by_distance(&mesh, &verts, distance, |p| model.transform_point3(p))?;
        if groups.is_empty() {
            return Err(format!("no vertices lie within {distance} m of each other"));
        }
        let out = l3d_ops::merge_verts(&mut mesh, &groups, &centres)?;
        Ok(self.keep_merged(object, mesh, out))
    }

    /// Keeps a merged mesh, selects the vertices the groups became and says how many went.
    fn keep_merged(&mut self, object: Id, mesh: EditMesh, out: l3d_ops::Merged) -> Value {
        let kept: Vec<Element> = out.verts.iter().map(|v| Element::Vertex(*v)).collect();
        let mut value = self.keep_changed(object, mesh, &kept);
        if let Some(fields) = value.as_object_mut() {
            fields.insert("removed".to_owned(), json!(out.removed));
        }
        value
    }

    /// Why the selection can't be bridged now, if it can't: bridge needs edges or faces.
    pub(crate) fn can_bridge(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.cover(&edit.selected).edges.is_empty() {
            Err("select two loops of border edges, or two faces to replace with a tunnel".to_owned())
        } else {
            Ok(())
        }
    }

    /// Joins two runs of open edges with a band of faces, and selects the band. When the selection covers faces,
    /// they are taken out first and the outlines of what they covered are joined, so two faces become a tunnel or a
    /// handle between them.
    pub(crate) fn bridge(&mut self) -> Result<Value, String> {
        self.can_bridge()?;
        let edit = self.editing()?;
        let (object, mut mesh) = (edit.object, EditMesh::clone(&edit.mesh));
        let covered = mesh.cover(&edit.selected);
        let mut edges: Vec<EdgeId> = if covered.faces.is_empty() {
            covered.edges.into_iter().collect()
        } else {
            // The outline of the covered faces: their edges that only one of them uses.
            let mut uses: HashMap<EdgeId, usize> = HashMap::new();
            for f in &covered.faces {
                for e in mesh.face_edges(*f) {
                    *uses.entry(e).or_default() += 1;
                }
            }
            let mut faces: Vec<FaceId> = covered.faces.iter().copied().collect();
            faces.sort_by_key(|f| Element::Face(*f).number());
            let corners: HashSet<VertId> = faces.iter().flat_map(|f| mesh.face_verts(*f)).collect();
            for f in faces {
                mesh.remove_face(f)?;
            }
            // Edges and vertices inside the taken-out faces would be left loose, so they go too.
            for (&e, &n) in &uses {
                if n > 1 && mesh.edge_faces(e).is_empty() {
                    mesh.remove_edge(e)?;
                }
            }
            for v in corners {
                if mesh.vert_edges(v).is_empty() {
                    mesh.remove_vert(v)?;
                }
            }
            uses.into_iter().filter(|(_, n)| *n == 1).map(|(e, _)| e).collect()
        };
        edges.sort_by_key(|e| Element::Edge(*e).number());
        let out = l3d_ops::bridge_edges(&mut mesh, &edges)?;
        Ok(self.keep_changed_faces(object, mesh, &out.faces))
    }

    /// Why the selection's edges can't be marked or cleared as seams now, if they can't.
    pub(crate) fn can_mark_seams(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.cover(&edit.selected).edges.is_empty() { Err("select the edges to cut the surface open along".to_owned()) } else { Ok(()) }
    }

    /// Marks every edge the selection covers as a UV seam, or with `seam` false clears the mark, and says how many
    /// edges changed and how many seams the mesh has. The selection stays.
    pub(crate) fn mark_seams(&mut self, seam: bool) -> Result<Value, String> {
        self.can_mark_seams()?;
        let edit = self.editing()?;
        let (object, mut mesh, selected) = (edit.object, EditMesh::clone(&edit.mesh), edit.selected.clone());
        let edges: Vec<EdgeId> = mesh.cover(&selected).edges.into_iter().filter(|e| mesh.is_seam(*e) != seam).collect();
        if edges.is_empty() {
            return Err(if seam { "the selected edges are seams already" } else { "none of the selected edges is a seam" }.to_owned());
        }
        for e in &edges {
            mesh.set_seam(*e, seam)?;
        }
        let mut value = self.keep_changed(object, mesh, &selected);
        if let Some(fields) = value.as_object_mut() {
            fields.insert("changed".to_owned(), json!(edges.len()));
        }
        Ok(value)
    }

    /// Why the mesh can't be unwrapped now, if it can't.
    pub(crate) fn can_unwrap(&self) -> Result<(), String> {
        let edit = self.editing()?;
        if edit.mesh.face_count() == 0 {
            Err("the mesh has no faces to unwrap".to_owned())
        } else if edit.mesh.face_count() > l3d_ops::MAX_UNWRAP_FACES {
            Err(format!("unwrap lays out up to {} faces, and this mesh has {}", l3d_ops::MAX_UNWRAP_FACES, edit.mesh.face_count()))
        } else {
            Ok(())
        }
    }

    /// Lays every face of the edited mesh out on the texture square, cut open along its seams, `margin` of the square
    /// apart, and says how many pieces it made and how many of them close up on themselves with no seam to open them.
    /// The selection stays.
    pub(crate) fn unwrap(&mut self, margin: f32) -> Result<Value, String> {
        self.can_unwrap()?;
        let edit = self.editing()?;
        let (object, mut mesh, selected) = (edit.object, EditMesh::clone(&edit.mesh), edit.selected.clone());
        let out = l3d_ops::unwrap(&mut mesh, margin)?;
        let mut value = self.keep_changed(object, mesh, &selected);
        if let Some(fields) = value.as_object_mut() {
            fields.insert("charts".to_owned(), json!(out.charts));
            fields.insert("closed".to_owned(), json!(out.closed));
        }
        Ok(value)
    }

    /// `mesh.uvs`: in Edit mode, where each face's corners sit on the texture, `{"faces": [[[u, v], …], …],
    /// "missing"}`, for the faces that have a place at every corner, and how many faces have none yet.
    pub(crate) fn uvs_json(&self) -> Result<Value, String> {
        let mesh = &self.editing()?.mesh;
        let placed: Vec<Value> =
            mesh.faces().filter_map(|f| mesh.face_uvs(f)).map(|uvs| json!(uvs.iter().map(|p| p.to_array()).collect::<Vec<_>>())).collect();
        let missing = mesh.face_count() - placed.len();
        Ok(json!({"faces": placed, "missing": missing}))
    }

    /// Replaces object `id`'s polygons, and the triangles its modifier stack makes of them.
    pub(crate) fn set_polygons(&mut self, id: Id, polygons: EditMesh) {
        self.polygons.insert(id, Arc::new(polygons));
        self.sources.remove(&id);
        if self.run_stack(id).is_err()
            && let Some(polygons) = self.polygons.get(&id)
        {
            // A stack that ran before fails only if the new polygons break it; the view then shows them as they are.
            self.meshes.insert(id, Arc::new(polygons.to_tri_mesh().0));
        }
    }

    /// `session.edit`: which object is being edited, the kind the pointer picks, the selected elements' ids (the
    /// active one last), how many of each kind the mesh has, how many edges are UV seams and how many faces have a
    /// place on the texture. `object` is null outside Edit mode.
    pub(crate) fn edit_json(&self) -> Value {
        let kind = self.element_kind.name();
        match self.editing() {
            Ok(edit) => json!({
                "object": edit.object.get(),
                "kind": kind,
                "selected": edit.selected.iter().map(|e| e.number()).collect::<Vec<_>>(),
                "active": edit.selected.last().map(|e| e.number()),
                "vertices": edit.mesh.vert_count(),
                "edges": edit.mesh.edge_count(),
                "faces": edit.mesh.face_count(),
                "seams": edit.mesh.seam_count(),
                "unwrapped": edit.mesh.uv_face_count(),
            }),
            Err(_) => json!({"object": null, "kind": kind, "selected": [], "active": null}),
        }
    }

    /// `mesh.elements`: every element of the kind the pointer picks, with its id, where it is in the object's own
    /// space (a vertex's place, an edge's middle, a face's centre) and whether it is selected.
    pub(crate) fn elements_json(&self) -> Result<Value, String> {
        let edit = self.editing()?;
        let mesh = &edit.mesh;
        let covered = mesh.cover(&edit.selected);
        let kind = self.element_kind;
        let elements: Vec<Value> = mesh
            .elements(kind)
            .into_iter()
            .filter_map(|e| {
                let at = match e {
                    Element::Vertex(v) => mesh.position(v)?,
                    Element::Edge(edge) => {
                        let [a, b] = mesh.edge_verts(edge)?;
                        (mesh.position(a)? + mesh.position(b)?) / 2.0
                    }
                    Element::Face(f) => mesh.face_center(f)?,
                };
                Some(json!({"id": e.number(), "position": at.to_array(), "selected": covered.contains(e)}))
            })
            .collect();
        Ok(json!({"kind": kind.name(), "elements": elements}))
    }
}

const FLAT: &str = "the object is flattened to nothing, so its mesh can't be changed in the view";

/// The average length in the world of `faces`' edges, with the object at `model`.
fn mean_edge(mesh: &EditMesh, faces: &[FaceId], model: Mat4) -> f32 {
    let lengths: Vec<f32> = faces
        .iter()
        .flat_map(|f| {
            let points: Vec<Vec3> = mesh.face_verts(*f).into_iter().filter_map(|v| mesh.position(v)).map(|p| model.transform_point3(p)).collect();
            points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a.distance(*b)).collect::<Vec<_>>()
        })
        .collect();
    lengths.iter().sum::<f32>() / lengths.len().max(1) as f32
}
