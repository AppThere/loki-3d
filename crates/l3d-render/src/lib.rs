//! The viewport, drawn with wgpu: shaded meshes, the ground grid and axes, empties, and a flat overlay, rendered
//! off screen and read back as RGBA pixels.
//!
//! This is phase 0's view: the desktop shows the read-back pixels (the plan's "desktop v1"), and Android draws the same
//! way until its `SurfaceView` path lands. Overlays are drawn here, inside the view, so they never lag behind it.
//! Every crate that draws uses the wgpu re-exported here, so the whole app stays on the one pinned version (30, the
//! same as TextureCraft's).
//!
//! * [`Gpu::shared`] opens the one GPU device every view shares, the first time a view is drawn.
//! * [`ViewRenderer`] draws one view: [`ViewRenderer::render`] takes a [`Frame`] (a [`RenderScene`], an
//!   [`OrbitCamera`], a [`Style`], a [`Shading`] and an [`Overlay`]) and answers an [`Image`].
//! * [`RenderScene::pick`] answers which object is under a point of the view, for clicking to select.
//! * In Edit mode a scene carries an [`EditOverlay`]: the view draws the edited mesh's vertices, edges or face
//!   centres over it, the selected ones larger and in the selection colour, and [`RenderScene::pick_element`]
//!   answers which element is under a point.
//! * [`Gizmo`] is the set of handles for moving, turning and scaling the selection by dragging, and
//!   [`RenderScene::edited`] shows a drag on them before the engine makes it.

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use l3d_mesh::{EditMesh, Element, ElementKind, TriMesh};

mod camera;
mod gizmo;
mod gpu;
mod pick;
mod surface;
mod view;

pub use camera::OrbitCamera;
pub use gizmo::{Edit, Gizmo, Handle, Screen, Tool};
pub use gpu::Gpu;
pub use pick::{Ray, screen_projection};
pub use surface::ViewSurface;
pub use view::{Frame, ViewRenderer};
pub use wgpu;

/// One mesh to draw, where it is in the world.
#[derive(Clone, Debug)]
pub struct MeshInstance {
    /// The object the mesh belongs to, as the engine names it: [`RenderScene::pick`] answers it.
    pub id: u64,
    /// Shared with the document, so a scene snapshot copies no vertices. The renderer keeps each mesh on the GPU for as
    /// long as the same `Arc` is drawn.
    pub mesh: Arc<TriMesh>,
    /// Object space to world space.
    pub model: Mat4,
    /// Drawn in the style's selection colour, with its bounding box outlined.
    pub selected: bool,
    /// The world matrix of the selected object this one moves with when the selection is moved, turned or scaled:
    /// the outermost selected one among itself and its ancestors. `None` when neither it nor any ancestor is selected.
    pub carrier: Option<Mat4>,
}

/// An empty, drawn as a small axis cross.
#[derive(Clone, Copy, Debug)]
pub struct EmptyInstance {
    /// The object, as the engine names it: [`RenderScene::pick`] answers it.
    pub id: u64,
    /// Object space to world space.
    pub model: Mat4,
    /// Drawn in the style's selection colour, with a box around it.
    pub selected: bool,
    /// The world matrix of the selected object this one moves with when the selection is moved, turned or scaled:
    /// the outermost selected one among itself and its ancestors. `None` when neither it nor any ancestor is selected.
    pub carrier: Option<Mat4>,
}

/// What a view draws: a snapshot of the document, made by the engine whenever the document changes.
#[derive(Clone, Debug, Default)]
pub struct RenderScene {
    pub meshes: Vec<MeshInstance>,
    pub empties: Vec<EmptyInstance>,
    /// The world matrix of the active object, the one selected last, where the handles sit.
    pub active: Option<Mat4>,
    /// The mesh being edited, in Edit mode.
    pub edit: Option<EditOverlay>,
}

/// The mesh Edit mode is working on, and what of it is selected.
#[derive(Clone, Debug)]
pub struct EditOverlay {
    /// The edited object's id, as its [`MeshInstance`] has it.
    pub object: u64,
    /// Shared with the engine's edit state, so a scene snapshot copies no vertices.
    pub mesh: Arc<EditMesh>,
    /// Object space to world space.
    pub model: Mat4,
    /// The kind of element the pointer picks: vertices are drawn in vertex selection, face centres in face selection,
    /// and edges always.
    pub kind: ElementKind,
    /// The selected elements; each is drawn with everything it covers (see [`EditMesh::cover`]).
    pub selected: Vec<Element>,
}

impl EditOverlay {
    /// Where the handles sit for the selected elements: at the middle of what they cover, with the object's own axes.
    /// `None` when nothing is selected.
    pub fn frame(&self) -> Option<Mat4> {
        let centre = self.mesh.selection_centre(&self.selected)?;
        let mut frame = self.model;
        frame.w_axis = self.model.transform_point3(centre).extend(1.0);
        frame.is_finite().then_some(frame)
    }

    /// The mesh with what the selection covers moved by `world`, a change made in the world's space.
    pub fn moved(&self, world: Mat4) -> Result<EditMesh, String> {
        let inverse = self.model.inverse();
        if self.model.determinant().abs() < 1e-12 || !inverse.is_finite() {
            return Err("the object is flattened to nothing, so its mesh can't be changed in the view".to_owned());
        }
        let mut mesh = (*self.mesh).clone();
        mesh.transform_selected(&self.selected, inverse * world * self.model)?;
        Ok(mesh)
    }
}

impl RenderScene {
    /// The triangles the view draws each frame.
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(|m| m.mesh.triangle_count()).sum()
    }

    /// A sphere around everything in the scene, as its centre and radius; `None` for an empty scene.
    pub fn bounds(&self) -> Option<(Vec3, f32)> {
        let corners = self.meshes.iter().filter_map(|m| {
            let (lo, hi) = m.mesh.bounds()?;
            let box_corners = [0, 1, 2, 3, 4, 5, 6, 7]
                .map(|i| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }));
            Some(box_corners.map(|c| m.model.transform_point3(c)))
        });
        let points: Vec<Vec3> = corners.flatten().chain(self.empties.iter().map(|e| e.model.transform_point3(Vec3::ZERO))).collect();
        let first = *points.first()?;
        let (lo, hi) = points.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let center = (lo + hi) / 2.0;
        Some((center, ((hi - lo).length() / 2.0).max(0.5)))
    }
}

/// How a view draws meshes. Each view has its own, so one view can show edges while another shows solid faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shading {
    /// Lit faces.
    #[default]
    Solid,
    /// Only the triangles' edges, in the mesh's colour, with everything behind them showing through.
    Wireframe,
    /// Lit faces with their triangles' edges drawn over them.
    Edges,
    /// See-through faces with their edges, so what is behind or inside a mesh shows.
    XRay,
}

impl Shading {
    pub const ALL: [Shading; 4] = [Shading::Solid, Shading::Wireframe, Shading::Edges, Shading::XRay];

    /// The name commands and the stats use.
    pub fn name(self) -> &'static str {
        match self {
            Shading::Solid => "solid",
            Shading::Wireframe => "wireframe",
            Shading::Edges => "edges",
            Shading::XRay => "xray",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Whether meshes are drawn with their edges.
    pub(crate) fn edges(self) -> bool {
        self != Shading::Solid
    }
}

/// An sRGB colour, each channel 0 to 1, as the front end's theme gives it.
pub type Rgb = [f32; 3];

/// The view's colours. They come from the front end's theme, so the view follows light and dark themes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub background: Rgb,
    pub grid: Rgb,
    /// The X axis line on the ground.
    pub axis_x: Rgb,
    /// The handles along and around the Y axis.
    pub axis_y: Rgb,
    /// The Z axis line on the ground.
    pub axis_z: Rgb,
    pub mesh: Rgb,
    /// Edges drawn over lit faces, in the edges shading.
    pub wire: Rgb,
    pub empty: Rgb,
    /// What is selected: selected meshes are tinted with it and outlined by their bounding box in it.
    pub selected: Rgb,
    /// Edges marked as UV seams in Edit mode, which are also drawn wider than the others.
    pub seam: Rgb,
    /// The pen test's strokes.
    pub stroke: Rgb,
    /// The pen test's tilt marks.
    pub tilt: Rgb,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            background: [0.13, 0.14, 0.16],
            grid: [0.27, 0.28, 0.31],
            axis_x: [0.78, 0.33, 0.33],
            axis_y: [0.42, 0.70, 0.35],
            axis_z: [0.33, 0.52, 0.82],
            mesh: [0.72, 0.73, 0.75],
            wire: [0.20, 0.21, 0.24],
            empty: [0.85, 0.85, 0.85],
            selected: [0.94, 0.63, 0.25],
            seam: [0.56, 0.06, 0.28],
            stroke: [0.52, 0.69, 0.87],
            tilt: [0.95, 0.75, 0.35],
        }
    }
}

/// One sample of a pen stroke on the overlay, in pixels from the view's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    /// 0 to 1.
    pub pressure: f32,
    /// The pen's lean in degrees along x and y (the Pointer Events convention), when the pen reports it.
    pub tilt: Option<(f32, f32)>,
}

/// What is drawn flat over the scene.
#[derive(Clone, Copy, Debug, Default)]
pub struct Overlay<'a> {
    /// The pen test's strokes: each is drawn as a ribbon as wide as the pressure, with a mark showing the tilt.
    pub strokes: &'a [Vec<StrokePoint>],
    /// Pixels per density-independent pixel, so lines keep their size on dense screens.
    pub scale: f32,
    /// The handles on the selection, drawn over everything so they can always be taken.
    pub gizmo: Option<Gizmo>,
    /// The knife line being drawn, from where the drag started to where it is now, in pixels from the top left.
    pub knife: Option<[Vec2; 2]>,
}

/// A rendered frame: opaque RGBA8, `width * height * 4` bytes, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[cfg(test)]
mod tests;
