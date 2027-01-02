//! Loki 3D's engine: the session that owns a document, and the commands that change it.
//!
//! Every front end (the Compose app through the C ABI, and later the CLI and MCP server in l3d-automation) reaches
//! the engine through [`Session::call`]: a method name and JSON params in, a JSON result or the engine's reason out.
//! The methods are the control protocol the other Loki engines answer:
//!
//! * `engine.version`: `{"name", "version"}`.
//! * `engine.commands`: every command, with `id`, `label`, `menu`, `params`, `shortcut`, `enabled` and
//!   `disabled_reason`.
//! * `engine.execute`: `{"command": id, "params": {…}}` runs a command.
//! * `scene.objects`: the scene's objects, in order: `{"id", "name", "kind", "parent", "triangles", "faces",
//!   "modifiers", "selected", "transform"}`. `faces` counts the polygons of a mesh made as polygons, and is null for
//!   one that is only triangles; `modifiers` is its modifier stack, as `modifier.list` gives it. The transform is
//!   relative to the parent, as `{"translation", "rotation", "scale"}`, the rotation in degrees about X, then Y, then
//!   Z.
//! * `session.selection`: `{"selected": [ids], "active": id or null}`, the active object being the one selected last.
//! * `session.edit`: in Edit mode, `{"object", "kind", "selected": [ids], "active", "vertices", "edges", "faces",
//!   "seams", "unwrapped"}`: the edited object, the kind of element the pointer picks (`vertex`, `edge` or `face`), the
//!   selected elements (the active one last), how many of each the mesh has, how many edges are UV seams and how
//!   many faces have a place on the texture. `object` is null outside Edit mode.
//! * `mesh.elements`: in Edit mode, `{"kind", "elements": [{"id", "position", "selected"}]}`, every element of the
//!   kind the pointer picks, where it is in the object's own space (a vertex's place, an edge's middle, a face's
//!   centre), for choosing ids to pass to `mesh.select`.
//! * `mesh.uvs`: in Edit mode, `{"faces": [[[u, v], …], …], "missing"}`, where the corners of each face that has been
//!   unwrapped sit on the texture square, and how many faces have no place yet.
//! * `modifier.list`: `{"id"?}` (the active object when left out) answers `{"object", "modifiers", "triangles"}`, the
//!   object's modifier stack top to bottom, each as `{"type", "name", "enabled", …settings}`, and the triangles the
//!   finished shape draws as. `modifier.add`, `modifier.set`, `modifier.move`, `modifier.apply` and `modifier.remove`
//!   change the stack; the stack runs over the object's polygons, which stay as they are, and the views, the exports
//!   and `triangles` show the result.
//! * `session.history`: `{"undo": [labels], "redo": [labels]}`, what undo would take back (the next one last) and
//!   what redo would make again (the next one last).
//! * `viewport.attach`: `{"width", "height", "scale", "style"?}` in pixels opens a 3D view and answers
//!   `{"viewport": id}`. The front end then draws it with [`viewport::frame`] and feeds it input with
//!   [`viewport::input`] (the C ABI's `l3d_viewport_frame` and `l3d_input`).
//! * `viewport.resize`: `{"viewport", "width", "height", "scale"}`. `viewport.detach`: `{"viewport"}`.
//! * `viewport.style`: `{"viewport", "style"}`, the theme's colours as `[r, g, b]` from 0 to 1 under the names of
//!   [`l3d_render::Style`]'s fields.
//! * `viewport.stats`: frames drawn, the last frame's time, triangles, the GPU, the last error, the last pen reading, the
//!   tool and the shading.
//! * `viewport.camera`: the camera's target, distance, yaw and pitch (degrees) and eye.
//!
//! [`Session::open_project`] and [`Session::save_project`] read and write Loki 3D's own `.loki3d` project file, which
//! keeps everything the document holds. [`Session::open_gltf`] and [`Session::save_gltf`] read and write glTF, and
//! [`Session::open_usd`] and [`Session::save_usd`] USD. They take bytes, for the app, which opens files through the
//! platform's picker. The `file.open` and `file.save` commands name files instead, and reach only the automation
//! folders the session was given ([`Session::set_file_roots`]).
//! * `session.document`: `{"path"}`, the project file the document was opened from or last saved as, or null.
//!
//! Clicking or tapping an object in a 3D view selects it, and Shift-clicking adds it to the selection or, when it is
//! already the active object, takes it out; clicking empty space selects nothing. The view works out what was under
//! the click and the session applies it at the start of its next call, so a front end reads the scene again after a
//! pointer goes up. `view.pick` does the same for a point given by number.
//!
//! In Edit mode (`mode.edit`, on the active mesh object) a click picks a vertex, edge or face of the mesh instead, as
//! `mesh.selectVertices`, `mesh.selectEdges` and `mesh.selectFaces` choose, and Shift-clicking adds to that selection
//! the same way. `object.selectAll` and `object.selectNone` then act on the elements. With the move, turn or scale tool
//! the handles sit in the middle of the selected elements and drag them, and `mesh.move`, `mesh.rotate` and
//! `mesh.scale` do the same by numbers. `mesh.extrude` pulls the selected faces out into new ones joined to the
//! rest by new side faces, and selects them; `mesh.inset` shrinks them inside a rim of new faces, and selects the
//! smaller faces; `mesh.loopCut` cuts the ring of four-sided faces across one selected edge into even strips, and
//! selects the new ring; `mesh.bevel` cuts off the selected edges with a new face each, and selects those;
//! `mesh.knife` cuts faces along a straight line across the view, which the knife tool draws with a drag, and selects
//! the new edges; `mesh.bridge` joins two runs of border edges, or the outlines of two selected faces it takes out,
//! with a band of faces, and selects it; `mesh.mergeAtCentre` and `mesh.mergeByDistance` join vertices into one;
//! `mesh.markSeam` and `mesh.clearSeam` mark the selected edges as UV seams or clear them, and `mesh.unwrap` lays every
//! face out flat on the texture square, cut open along the seams. A mesh
//! changed in Edit mode keeps its polygons from then on, and one read from a file is written
//! from them in place of the file's own copy.
//!
//! Every command that changes the document is one undo step, and a command that fails changes nothing. Selecting is
//! not a change to the document.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub use craft_mcp::roots::Roots;

use history::{History, Snapshot};
use l3d_core::{Id, ObjectKind, Scene, Transform};
use l3d_io::project::ProjectObject;
pub use l3d_io::usd::Format as UsdFormat;
use l3d_io::{Carried, ExportObject, Imported, Source};
use l3d_mesh::{EditMesh, ElementKind, TriMesh};
use l3d_modifiers::{MAX_MODIFIERS, Modifier};
use l3d_render::{Edit, EmptyInstance, MeshInstance, RenderScene, Style};
use serde_json::{Value, json};

mod commands;
mod edit;
mod files;
mod history;
pub mod input;
mod stack;
pub mod viewport;

pub use commands::{COMMANDS, CommandSpec};
/// The renderer, for the platform layer that makes window surfaces on its GPU instance ([`viewport::attach_surface`]).
pub use l3d_render as render;
use viewport::ViewAction;
pub use viewport::ViewportShared;

/// The app's name, as the front ends show it.
pub const APP_NAME: &str = "Loki 3D";

/// What the pen and pointer do in the viewport. Object mode and Edit mode's selecting are built so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Object,
    Edit,
    Sculpt,
    Paint,
    Pose,
}

impl Mode {
    /// The name the command interface uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Edit => "edit",
            Self::Sculpt => "sculpt",
            Self::Paint => "paint",
            Self::Pose => "pose",
        }
    }
}

/// One open document and the state of its window.
#[derive(Debug)]
pub struct Session {
    scene: Scene,
    mode: Mode,
    /// The geometry of each mesh object, as the views draw it and the files write it.
    meshes: HashMap<Id, Arc<TriMesh>>,
    /// The polygons of each mesh object made as polygons, which its entry in `meshes` is cut from.
    polygons: HashMap<Id, Arc<EditMesh>>,
    /// The modifier stack of each mesh object that has one, which runs over its entry in `polygons` to make its entry
    /// in `meshes`.
    modifiers: HashMap<Id, Arc<Vec<Modifier>>>,
    /// What each stack with boolean modifiers last ran with, so it runs again when an object it uses moves or
    /// changes shape.
    boolean_inputs: HashMap<Id, Vec<stack::BooleanInput>>,
    /// The file the document was opened from, for what the scene doesn't hold yet (materials, skins, morph targets).
    file: Carried,
    /// Which of that file's objects each scene object came from.
    sources: HashMap<Id, Source>,
    /// The selected objects, the active one last.
    selection: Vec<Id>,
    /// The mesh being edited, in Edit mode.
    edit: Option<edit::EditState>,
    /// The kind of element Edit mode picks, kept between visits.
    element_kind: ElementKind,
    /// The changes that undo and redo can take back and make again.
    history: History,
    /// The open 3D views, the one attached last first in line for the `view.*` commands.
    views: Vec<Arc<ViewportShared>>,
    /// The folders `file.open` and `file.save` may reach; none until they are set.
    roots: Option<Roots>,
    /// The project file the document was opened from or last saved as, which `file.save` writes back to.
    path: Option<PathBuf>,
}

impl Drop for Session {
    fn drop(&mut self) {
        for v in &self.views {
            v.detach();
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// A session with an empty scene, in object mode.
    pub fn new() -> Self {
        Self {
            scene: Scene::new(),
            mode: Mode::Object,
            meshes: HashMap::new(),
            polygons: HashMap::new(),
            modifiers: HashMap::new(),
            boolean_inputs: HashMap::new(),
            file: Carried::default(),
            sources: HashMap::new(),
            selection: Vec::new(),
            edit: None,
            element_kind: ElementKind::Vertex,
            history: History::default(),
            views: Vec::new(),
            roots: None,
            path: None,
        }
    }

    /// Opens a glTF or GLB file that names no other file in place of the document, and answers what the reader left
    /// out or repaired. The views keep their cameras and draw the new scene.
    pub fn open_gltf(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.open(l3d_io::gltf::read(bytes)?)
    }

    /// Opens a `.usda`, `.usdc` or `.usdz` file in place of the document, and answers what the reader left out. Only
    /// the file itself is read: the other files it refers to aren't, and the warnings say so.
    pub fn open_usd(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.open(l3d_io::usd::read(bytes)?)
    }

    /// Opens a Loki 3D project file in place of the document, and answers what was damaged and left out. Objects keep
    /// their ids, and the file the project was opened from comes back with it.
    pub fn open_project(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        let (project, warnings) = l3d_io::project::read(bytes)?;
        let mut scene = Scene::new();
        let mut meshes = HashMap::new();
        let mut polygons = HashMap::new();
        let mut stacks = HashMap::new();
        let mut sources = HashMap::new();
        let mut warnings = warnings;
        for o in &project.objects {
            scene.add_with_id(o.id, o.name.clone(), o.kind, o.transform).map_err(|e| e.to_string())?;
            if let Some(mesh) = &o.mesh {
                meshes.insert(o.id, Arc::clone(mesh));
            }
            if let Some(p) = &o.polygons {
                polygons.insert(o.id, Arc::clone(p));
                let mut stack = Vec::new();
                for m in &o.modifiers {
                    match Modifier::from_json(m) {
                        Ok(m) if stack.len() < MAX_MODIFIERS => stack.push(m),
                        Ok(_) => warnings.push(format!("{} has more than {MAX_MODIFIERS} modifiers, so the rest were left out", o.name)),
                        Err(why) => warnings.push(format!("one of {}'s modifiers was left out: {why}", o.name)),
                    }
                }
                if !stack.is_empty() {
                    stacks.insert(o.id, Arc::new(stack));
                }
            }
            if let Some(source) = o.source {
                sources.insert(o.id, source);
            }
        }
        for o in &project.objects {
            scene.set_parent(o.id, o.parent).map_err(|e| e.to_string())?;
        }
        scene.reserve_id(Id::from_raw(project.last_id));
        (self.scene, self.meshes, self.polygons, self.modifiers, self.sources, self.file) =
            (scene, meshes, polygons, stacks, sources, project.carried);
        // The saved shapes are what the stacks made; running them again keeps the two in step if one was left out.
        let stacked: Vec<Id> = self.modifiers.keys().copied().collect();
        for id in stacked {
            if let Err(why) = self.run_stack(id) {
                warnings.push(why);
            }
        }
        // Stacks that use other objects run again once those objects' own stacks have run.
        self.boolean_inputs.clear();
        if let Err(why) = self.refresh_booleans() {
            warnings.push(why);
        }
        self.selection.clear();
        self.settle_edit();
        self.history.clear();
        self.path = None;
        self.refresh_views();
        Ok(warnings)
    }

    /// The document as a Loki 3D project file, which reopens as it is now.
    pub fn save_project(&self) -> Result<Vec<u8>, String> {
        let objects = self
            .scene
            .objects()
            .iter()
            .map(|o| ProjectObject {
                id: o.id,
                name: o.name.clone(),
                kind: o.kind,
                parent: o.parent,
                transform: o.transform,
                source: self.sources.get(&o.id).copied(),
                mesh: self.meshes.get(&o.id).cloned(),
                polygons: self.polygons.get(&o.id).cloned(),
                modifiers: self.modifiers.get(&o.id).map(|stack| stack.iter().map(Modifier::to_json).collect()).unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        l3d_io::project::write(&objects, self.scene.last_id(), &self.file, &format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION")))
    }

    fn open(&mut self, imported: Imported) -> Result<Vec<String>, String> {
        let mut scene = Scene::new();
        let mut meshes = HashMap::new();
        let mut sources = HashMap::new();
        let mut ids: Vec<Id> = Vec::with_capacity(imported.objects.len());
        for o in imported.objects {
            let kind = if o.mesh.is_some() { ObjectKind::Mesh } else { ObjectKind::Empty };
            let id = scene.add(o.name, kind, o.transform);
            if let Some(parent) = o.parent.and_then(|p| ids.get(p).copied()) {
                scene.set_parent(id, Some(parent)).map_err(|e| e.to_string())?;
            }
            if let Some(mesh) = o.mesh {
                meshes.insert(id, Arc::new(mesh));
            }
            sources.insert(id, o.source);
            ids.push(id);
        }
        (self.scene, self.meshes, self.sources, self.file) = (scene, meshes, sources, imported.carried);
        self.polygons.clear();
        self.modifiers.clear();
        self.selection.clear();
        self.settle_edit();
        self.history.clear();
        self.path = None;
        self.refresh_views();
        Ok(imported.warnings)
    }

    /// The document as a GLB file, and what couldn't be written, in words a person can read. Objects opened from a
    /// file keep what the scene doesn't hold yet; meshes made here are written with their normals.
    pub fn save_gltf(&self) -> Result<(Vec<u8>, Vec<String>), String> {
        l3d_io::gltf::write(&self.file, &self.export_objects())
    }

    /// The document as USD in the given form, and what couldn't be written. Objects opened from a USD file keep
    /// everything the file had on them and under them (materials, other attributes, animation) unless they were moved,
    /// in which case their transform is written anew; meshes made here are written as triangle meshes.
    pub fn save_usd(&self, format: UsdFormat) -> Result<(Vec<u8>, Vec<String>), String> {
        l3d_io::usd::write(&self.file, &self.export_objects(), format)
    }

    /// The scene's objects for a writer, parents before children: down from each top-level object, in the order the
    /// scene lists them.
    fn export_objects(&self) -> Vec<ExportObject<'_>> {
        let objects = self.scene.objects();
        let mut order: Vec<usize> = Vec::with_capacity(objects.len());
        let mut stack: Vec<usize> = (0..objects.len()).rev().filter(|&i| objects[i].parent.is_none()).collect();
        while let Some(i) = stack.pop() {
            order.push(i);
            let id = objects[i].id;
            stack.extend((0..objects.len()).rev().filter(|&c| objects[c].parent == Some(id)));
        }
        let at: HashMap<Id, usize> = order.iter().enumerate().map(|(k, &i)| (objects[i].id, k)).collect();
        order
            .iter()
            .map(|&i| {
                let o = &objects[i];
                ExportObject {
                    name: &o.name,
                    parent: o.parent.and_then(|p| at.get(&p).copied()),
                    transform: o.transform,
                    source: self.sources.get(&o.id).copied(),
                    mesh: self.meshes.get(&o.id).map(|m| &**m),
                }
            })
            .collect()
    }

    /// Hands the views the scene as it stands now.
    fn refresh_views(&self) {
        let scene = Arc::new(self.render_scene());
        for v in &self.views {
            v.with(|v| v.set_scene(Arc::clone(&scene)));
        }
    }

    /// The document's scene.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The current mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Runs a control-protocol method; the result, or the engine's reason in words a person can read.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        self.take_view_actions();
        match method {
            "engine.version" => Ok(json!({"name": APP_NAME, "version": env!("CARGO_PKG_VERSION")})),
            "engine.commands" => Ok(Value::Array(COMMANDS.iter().map(|c| c.describe(self)).collect())),
            "engine.execute" => {
                let id = params.get("command").and_then(Value::as_str).ok_or("engine.execute needs a \"command\" id")?;
                let args = params.get("params").cloned().unwrap_or_else(|| json!({}));
                if !args.is_object() {
                    return Err(format!("the params of {id} must be an object"));
                }
                self.execute(id, &args)
            }
            "scene.objects" => Ok(self.objects_json()),
            "session.mode" => Ok(json!({"mode": self.mode.name()})),
            "session.selection" => Ok(self.selection_json()),
            "session.edit" => Ok(self.edit_json()),
            "mesh.elements" => self.elements_json(),
            "mesh.uvs" => self.uvs_json(),
            "modifier.list" => self.list_modifiers(params),
            "session.document" => Ok(json!({"path": self.path.as_ref().map(|p| p.display().to_string())})),
            "session.history" => Ok(json!({"undo": self.history.undo_labels(), "redo": self.history.redo_labels()})),
            "viewport.attach" => {
                let (w, h, scale) = size_params(params)?;
                let style = style_param(params.get("style"), Style::default())?;
                let view = ViewportShared::attach(w, h, scale, style, Arc::new(self.render_scene()))?;
                let id = view.id;
                self.views.push(view);
                Ok(json!({"viewport": id}))
            }
            "viewport.resize" => {
                let (w, h, scale) = size_params(params)?;
                self.view(params)?.with(|v| v.resize(w, h, scale))?;
                Ok(json!({}))
            }
            "viewport.detach" => {
                let view = self.view(params)?;
                view.detach();
                self.views.retain(|v| !Arc::ptr_eq(v, &view));
                Ok(json!({}))
            }
            "viewport.style" => {
                let view = self.view(params)?;
                let style = style_param(params.get("style"), Style::default())?;
                view.with(|v| v.set_style(style));
                Ok(json!({}))
            }
            "viewport.stats" => Ok(self.view(params)?.with(|v| v.stats())),
            "viewport.camera" => Ok(self.view(params)?.with(|v| v.camera_json())),
            other => Err(format!("there is no method {other}")),
        }
    }

    /// Runs one command by id, if it can run now. A command that changes the document becomes one undo step; one
    /// that fails leaves the document as it was.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        let spec = COMMANDS.iter().find(|c| c.id == id).ok_or_else(|| format!("there is no command {id}"))?;
        (spec.enabled)(self)?;
        let before = spec.undo.is_some().then(|| self.snapshot());
        let out = match (spec.run)(self, params) {
            Ok(out) => out,
            Err(e) => {
                if let Some(before) = before {
                    self.restore(before);
                }
                return Err(e);
            }
        };
        // A mesh cut by an object that this command moved or reshaped follows it.
        if let Some(before) = &before
            && let Err(e) = self.refresh_booleans()
        {
            self.restore(before.clone());
            return Err(e);
        }
        if let (Some(label), Some(before)) = (spec.undo, before) {
            self.history.record(label, before);
        }
        self.settle_edit();
        // The view commands leave the document as it was, except picking, which changes what is drawn selected.
        if !id.starts_with("view.") || id == "view.pick" {
            self.refresh_views();
        }
        Ok(out)
    }

    /// The document as it stands, for the undo journal.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            scene: self.scene.clone(),
            meshes: self.meshes.clone(),
            polygons: self.polygons.clone(),
            modifiers: self.modifiers.clone(),
            sources: self.sources.clone(),
            selection: self.selection.clone(),
        }
    }

    /// Puts the document back as a snapshot had it. Ids handed out since stay used, so an id never names two things.
    fn restore(&mut self, mut state: Snapshot) {
        state.scene.reserve_ids_of(&self.scene);
        (self.scene, self.meshes, self.polygons, self.modifiers, self.sources, self.selection) =
            (state.scene, state.meshes, state.polygons, state.modifiers, state.sources, state.selection);
    }

    /// Takes the last change back and answers its label.
    fn undo(&mut self) -> Result<&'static str, String> {
        let (label, state) = self.history.undo(self.snapshot()).ok_or("there is nothing to undo")?;
        self.restore(state);
        Ok(label)
    }

    /// Makes the last undone change again and answers its label.
    fn redo(&mut self) -> Result<&'static str, String> {
        let (label, state) = self.history.redo(self.snapshot()).ok_or("there is nothing to redo")?;
        self.restore(state);
        Ok(label)
    }

    /// The view a `viewport.*` call names, by its `viewport` id.
    fn view(&self, params: &Value) -> Result<Arc<ViewportShared>, String> {
        let id = params.get("viewport").and_then(Value::as_u64).ok_or("needs a \"viewport\" id")?;
        self.views.iter().find(|v| v.id == id).cloned().ok_or_else(|| format!("this session has no 3D view {id}"))
    }

    /// The view the `view.*` commands act on: the one attached last.
    pub(crate) fn active_view(&self) -> Result<&Arc<ViewportShared>, String> {
        self.views.last().ok_or_else(|| "no 3D view is open".to_owned())
    }

    /// What the views draw: each mesh where it sits in the world, and each empty, marked when selected, with what
    /// each moves with when the selection is dragged by its handles.
    fn render_scene(&self) -> RenderScene {
        let editing = self.editing().ok();
        // In Edit mode the handles move the selected elements, so they sit in the middle of them, and the edited
        // object is drawn plain so its selected elements stand out.
        let edit = self.edit_overlay();
        let active = match &edit {
            Some(overlay) => overlay.frame(),
            None => self.selection.last().and_then(|id| self.scene.world_matrix(*id)),
        };
        let mut out = RenderScene { active, edit, ..RenderScene::default() };
        for o in self.scene.objects() {
            let Some(model) = self.scene.world_matrix(o.id) else { continue };
            let (id, selected) = (o.id.get(), self.selection.contains(&o.id) && editing.is_none_or(|e| e.object != o.id));
            let carrier = self.carrier(o.id).and_then(|c| self.scene.world_matrix(c));
            match o.kind {
                ObjectKind::Empty => out.empties.push(EmptyInstance { id, model, selected, carrier }),
                ObjectKind::Mesh => {
                    if let Some(mesh) = self.meshes.get(&o.id) {
                        out.meshes.push(MeshInstance { id, mesh: Arc::clone(mesh), model, selected, carrier });
                    }
                }
            }
        }
        out
    }

    /// The outermost selected object among `id` and its ancestors, which the transform commands move and `id` moves
    /// with; `None` when neither it nor any ancestor is selected.
    fn carrier(&self, id: Id) -> Option<Id> {
        let (mut at, mut found) = (Some(id), None);
        for _ in 0..=self.scene.objects().len() {
            let Some(here) = at else { break };
            if self.selection.contains(&here) {
                found = Some(here);
            }
            at = self.scene.get(here).and_then(|o| o.parent);
        }
        found
    }

    /// Makes the clicks and handle drags every view kept since the last call, in order: a click selects, and a
    /// drag runs the transform command it stands for, as one undo step.
    fn take_view_actions(&mut self) {
        let actions: Vec<(Arc<ViewportShared>, ViewAction)> =
            self.views.iter().flat_map(|v| v.with(|s| s.take_actions()).into_iter().map(move |a| (Arc::clone(v), a))).collect();
        if actions.is_empty() {
            return;
        }
        for (view, action) in actions {
            match action {
                ViewAction::Pick(p) => {
                    // A click made just before Edit mode began picked an object; it is dropped rather than leave
                    // Edit mode.
                    if self.mode != Mode::Edit {
                        self.apply_pick(p.id, p.extend);
                    }
                }
                ViewAction::PickElement(p) => self.apply_element_pick(p.element, p.mesh, p.extend),
                ViewAction::Edit(edit) => {
                    let (id, by) = match edit {
                        Edit::Move(by) => ("move", by.to_array()),
                        Edit::Rotate { axis, degrees } => ("rotate", std::array::from_fn(|i| if i == axis { degrees } else { 0.0 })),
                        Edit::Scale(factors) => ("scale", factors.to_array()),
                    };
                    // In Edit mode the handles move the selected elements.
                    let id = format!("{}.{id}", if self.mode == Mode::Edit { "mesh" } else { "object" });
                    let id = id.as_str();
                    if let Err(e) = self.execute(id, &json!({"by": by})) {
                        view.with(|v| v.note_error(e));
                    }
                }
                ViewAction::Knife([from, to]) => {
                    // A line drawn just before Edit mode ended cuts nothing.
                    if self.mode == Mode::Edit
                        && let Err(e) = self.execute("mesh.knife", &json!({"from": [from.x, from.y], "to": [to.x, to.y]}))
                    {
                        view.with(|v| v.note_error(e));
                    }
                }
            }
        }
        // Also lets go of a drag the session couldn't make, which the views would otherwise go on showing.
        self.refresh_views();
    }

    /// Selects what a click picked: the object alone, or with `extend` added to the selection (or taken out of it
    /// when it is already the active object). A click on empty space selects nothing, unless it extends.
    fn apply_pick(&mut self, id: Option<u64>, extend: bool) {
        let id = id.and_then(|id| self.scene.objects().iter().map(|o| o.id).find(|o| o.get() == id));
        match (id, extend) {
            (Some(id), false) => self.selection = vec![id],
            (Some(id), true) if self.selection.last() == Some(&id) => self.selection.retain(|s| *s != id),
            (Some(id), true) => {
                self.selection.retain(|s| *s != id);
                self.selection.push(id);
            }
            (None, false) => self.selection.clear(),
            (None, true) => {}
        }
    }

    fn objects_json(&self) -> Value {
        Value::Array(
            self.scene
                .objects()
                .iter()
                .map(|o| {
                    let triangles = self.meshes.get(&o.id).map(|m| m.triangle_count());
                    let polygons = self.polygons.get(&o.id).map(|m| m.face_count());
                    json!({
                        "id": o.id.get(),
                        "name": o.name,
                        "kind": o.kind.name(),
                        "parent": o.parent.map(Id::get),
                        "triangles": triangles,
                        "faces": polygons,
                        "modifiers": self.modifiers.get(&o.id).map(|stack| stack.iter().map(Modifier::to_json).collect::<Vec<_>>()).unwrap_or_default(),
                        "selected": self.selection.contains(&o.id),
                        "transform": commands::transform_json(&o.transform),
                    })
                })
                .collect(),
        )
    }

    fn selection_json(&self) -> Value {
        json!({"selected": self.selection.iter().map(|id| id.get()).collect::<Vec<_>>(), "active": self.selection.last().map(|id| id.get())})
    }

    fn add_empty(&mut self, name: Option<&str>) -> Id {
        let name = name.map_or_else(|| format!("Empty {}", self.scene.objects().len() + 1), str::to_owned);
        let id = self.scene.add(name, ObjectKind::Empty, Transform::IDENTITY);
        self.selection = vec![id];
        id
    }

    fn add_mesh(&mut self, name: String, mesh: TriMesh) -> Id {
        let id = self.scene.add(name, ObjectKind::Mesh, Transform::IDENTITY);
        self.meshes.insert(id, Arc::new(mesh));
        self.selection = vec![id];
        id
    }

    /// Adds a mesh object made as polygons, selected, and answers its id and the triangles it draws as.
    fn add_polygons(&mut self, name: String, polygons: EditMesh) -> (Id, usize) {
        let (mesh, _) = polygons.to_tri_mesh();
        let triangles = mesh.triangle_count();
        let id = self.add_mesh(name, mesh);
        self.polygons.insert(id, Arc::new(polygons));
        (id, triangles)
    }

    fn delete(&mut self, id: Id) -> Result<(), String> {
        self.scene.remove(id).map_err(|e| e.to_string())?;
        self.meshes.remove(&id);
        self.polygons.remove(&id);
        self.modifiers.remove(&id);
        self.sources.remove(&id);
        self.selection.retain(|s| *s != id);
        Ok(())
    }
}

/// A view's `width` and `height` in pixels and its `scale` (pixels per point).
fn size_params(params: &Value) -> Result<(u32, u32, f32), String> {
    let dim = |k: &str| params.get(k).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(|| format!("needs a \"{k}\" in pixels"));
    let scale = params.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    Ok((dim("width")?, dim("height")?, scale))
}

/// A style from JSON: any of `Style`'s colours by name, each `[r, g, b]` from 0 to 1. Names left out keep `base`'s.
fn style_param(value: Option<&Value>, base: Style) -> Result<Style, String> {
    let Some(value) = value else { return Ok(base) };
    let map = value.as_object().ok_or("a style must be an object of colours")?;
    let mut style = base;
    for (name, v) in map {
        let slot = match name.as_str() {
            "background" => &mut style.background,
            "grid" => &mut style.grid,
            "axis_x" => &mut style.axis_x,
            "axis_y" => &mut style.axis_y,
            "axis_z" => &mut style.axis_z,
            "mesh" => &mut style.mesh,
            "wire" => &mut style.wire,
            "empty" => &mut style.empty,
            "selected" => &mut style.selected,
            "seam" => &mut style.seam,
            "stroke" => &mut style.stroke,
            "tilt" => &mut style.tilt,
            other => return Err(format!("a style has no colour {other}")),
        };
        let parts: Vec<f32> = v.as_array().into_iter().flatten().filter_map(Value::as_f64).map(|c| c as f32).collect();
        let [r, g, b] = parts[..] else { return Err(format!("the colour {name} must be [r, g, b]")) };
        if [r, g, b].iter().any(|c| !(0.0..=1.0).contains(c)) {
            return Err(format!("the colour {name} must be three numbers from 0 to 1"));
        }
        *slot = [r, g, b];
    }
    Ok(style)
}

#[cfg(test)]
mod tests;
