//! One view's renderer: its targets, pipelines and the meshes it has on the GPU.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use l3d_mesh::{ElementKind, TriMesh};
use wgpu::util::DeviceExt;

use crate::{EditOverlay, Gizmo, Gpu, Handle, Image, OrbitCamera, Overlay, RenderScene, Rgb, Screen, Shading, Style, Tool, ViewSurface};

pub(crate) const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Grid lines each side of the centre line.
const GRID_LINES: i32 = 20;
/// How far a selected mesh's colour moves toward the selection colour, 0 to 1.
const SELECTED_TINT: f32 = 0.6;
/// Edit mode's edges, in points wide, and as wide when selected, so a selected edge stands out by more than its colour.
const EDGE_WIDTH: f32 = 1.0;
const SELECTED_EDGE_WIDTH: f32 = 3.0;
/// Seams are wider than plain edges, so they show by shape as well as by colour.
const SEAM_EDGE_WIDTH: f32 = 2.0;
/// Edit mode's vertices and face centres, in points across, and as big when selected.
const POINT_SIZE: f32 = 5.0;
const SELECTED_POINT_SIZE: f32 = 9.0;
/// How much of the selection colour covers a selected face in Edit mode.
const FACE_TINT: f32 = 0.3;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    screen: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ObjectUniform {
    model: [[f32; 4]; 4],
    normal: [[f32; 4]; 4],
    color: [f32; 4],
    edge: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

/// A corner of one of Edit mode's marks: see `mark_vs` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct MarkVertex {
    position: [f32; 3],
    other: [f32; 3],
    offset: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct OverlayVertex {
    position: [f32; 2],
    color: [f32; 4],
}

/// A mesh's buffers on the GPU, kept while the same mesh is drawn.
struct GpuMesh {
    /// Holds the mesh, so its address can't be reused by another while this entry names it.
    _mesh: Arc<TriMesh>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    /// Each edge of the mesh's triangles once, as pairs of indices, made the first time a shading shows edges.
    edges: Option<(wgpu::Buffer, u32)>,
}

/// The textures a view draws into, for one size.
struct Targets {
    width: u32,
    height: u32,
    /// Multisampled colour, resolved into the final colour; `None` when the GPU draws without multisampling.
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    /// The colour texture and its readback buffer, when the view reads its pixels back rather than drawing on a
    /// window surface.
    offscreen: Option<Offscreen>,
}

struct Offscreen {
    resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    padded_row: u32,
}

/// One frame to draw: the scene from a camera, in a view `width` × `height` pixels, with its overlay.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub scene: &'a RenderScene,
    pub camera: &'a OrbitCamera,
    pub style: &'a Style,
    pub shading: Shading,
    pub overlay: &'a Overlay<'a>,
}

/// Where a frame's final colour goes.
enum Target<'a> {
    Offscreen,
    Surface(&'a wgpu::TextureView),
}

/// Draws one view. Made once per view and kept, so pipelines, targets and uploaded meshes are reused between frames.
pub struct ViewRenderer {
    gpu: Arc<Gpu>,
    mesh_pipeline: wgpu::RenderPipeline,
    xray_pipeline: wgpu::RenderPipeline,
    edge_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    mark_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    camera_buffer: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    object_layout: wgpu::BindGroupLayout,
    object_stride: u64,
    objects: Option<(wgpu::Buffer, wgpu::BindGroup, usize)>,
    meshes: HashMap<usize, GpuMesh>,
    targets: Option<Targets>,
}

impl std::fmt::Debug for ViewRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewRenderer").field("gpu", &self.gpu.describe()).field("meshes", &self.meshes.len()).finish_non_exhaustive()
    }
}

impl ViewRenderer {
    /// A renderer on `gpu`, with its pipelines built.
    pub fn new(gpu: Arc<Gpu>) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("view.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("view.wgsl").into()),
        });
        let uniform_entry = |dynamic: bool| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None },
            count: None,
        };
        let camera_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("camera"), entries: &[uniform_entry(false)] });
        let object_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("object"), entries: &[uniform_entry(true)] });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: std::mem::size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera_buffer.as_entire_binding() }],
        });
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&camera_layout), Some(&object_layout)],
            immediate_size: 0,
        });
        let flat_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flat"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });
        let samples = gpu.samples;
        // Whether a pipeline tests depth, and whether it writes it.
        let depth = |(test, write): (bool, bool)| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(if test { wgpu::CompareFunction::LessEqual } else { wgpu::CompareFunction::Always }),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let pipeline = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        topology: wgpu::PrimitiveTopology,
                        depth_test: (bool, bool),
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: wgpu::PrimitiveState {
                    topology,
                    // Only opaque faces are culled: see-through ones show their far side too.
                    cull_mode: if topology == wgpu::PrimitiveTopology::TriangleList && depth_test.1 { Some(wgpu::Face::Back) } else { None },
                    ..Default::default()
                },
                depth_stencil: Some(depth(depth_test)),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let mesh_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
        })];
        let line_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LineVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
        })];
        let overlay_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<OverlayVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
        })];
        let mark_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<MarkVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4],
        })];
        let (tri, lines) = (wgpu::PrimitiveTopology::TriangleList, wgpu::PrimitiveTopology::LineList);
        let (opaque, behind, over) = ((true, true), (true, false), (false, false));
        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let mesh_pipeline = pipeline("mesh", &scene_layout, "mesh_vs", "mesh_fs", &mesh_buffers, tri, opaque, None);
        let xray_pipeline = pipeline("x-ray", &scene_layout, "mesh_vs", "xray_fs", &mesh_buffers, tri, behind, blend);
        let edge_pipeline = pipeline("edges", &scene_layout, "edge_vs", "line_fs", &mesh_buffers, lines, opaque, None);
        let line_pipeline = pipeline("lines", &flat_layout, "line_vs", "line_fs", &line_buffers, lines, opaque, None);
        let mark_pipeline = pipeline("marks", &flat_layout, "mark_vs", "line_fs", &mark_buffers, tri, behind, blend);
        let overlay_pipeline = pipeline("overlay", &flat_layout, "overlay_vs", "line_fs", &overlay_buffers, tri, over, blend);
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let object_stride = (std::mem::size_of::<ObjectUniform>() as u64).div_ceil(align) * align;
        Self {
            gpu,
            mesh_pipeline,
            xray_pipeline,
            edge_pipeline,
            line_pipeline,
            mark_pipeline,
            overlay_pipeline,
            camera_buffer,
            camera_group,
            object_layout,
            object_stride,
            objects: None,
            meshes: HashMap::new(),
            targets: None,
        }
    }

    /// The device this renderer draws with.
    pub fn gpu(&self) -> &Arc<Gpu> {
        &self.gpu
    }

    /// Draws `frame` off screen and reads the pixels back.
    pub fn render(&mut self, frame: &Frame<'_>) -> Result<Image, String> {
        let (width, height) = (frame.width, frame.height);
        self.check_size(width, height)?;
        self.ensure_targets(width, height, true);
        let mut encoder = self.encode(frame, Target::Offscreen)?;
        let targets = self.targets.as_ref().ok_or("the view's textures were not made")?;
        let offscreen = targets.offscreen.as_ref().ok_or("the view's textures were not made")?;
        encoder.copy_texture_to_buffer(
            offscreen.resolved.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &offscreen.readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(offscreen.padded_row), rows_per_image: Some(height) },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let image = read_back(&self.gpu.device, width, height, offscreen)?;
        if let Some(e) = self.gpu.take_error() {
            return Err(format!("the GPU refused to draw the view: {e}"));
        }
        Ok(image)
    }

    /// Draws `frame` straight onto `surface`. False when the window took no frame this time (it is hidden or
    /// changing), so nothing was drawn.
    pub fn present(&mut self, surface: &mut ViewSurface, frame: &Frame<'_>) -> Result<bool, String> {
        let (width, height) = (frame.width, frame.height);
        self.check_size(width, height)?;
        let Some(texture) = surface.acquire(width, height)? else { return Ok(false) };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(COLOR_FORMAT), ..Default::default() });
        self.ensure_targets(width, height, false);
        let encoder = self.encode(frame, Target::Surface(&view))?;
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(texture);
        if let Some(e) = self.gpu.take_error() {
            return Err(format!("the GPU refused to draw the view: {e}"));
        }
        Ok(true)
    }

    fn check_size(&self, width: u32, height: u32) -> Result<(), String> {
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max || height > max {
            return Err(format!("a 3D view can't be {width} × {height} pixels (up to {max} each way)"));
        }
        Ok(())
    }

    /// Records one frame's drawing into a new encoder, with its final colour going to `target`.
    fn encode(&mut self, frame: &Frame<'_>, target: Target<'_>) -> Result<wgpu::CommandEncoder, String> {
        let Frame { width, height, scene, camera, style, shading, overlay } = *frame;
        self.upload_meshes(scene, shading);
        let has_objects = self.write_objects(scene, style, shading);
        let device = &self.gpu.device;
        let queue = &self.gpu.queue;

        let aspect = width as f32 / height as f32;
        let camera_data = CameraUniform {
            view_proj: camera.view_projection(aspect).to_cols_array_2d(),
            eye: camera.eye().extend(1.0).to_array(),
            screen: [width as f32, height as f32, 1.0 / width as f32, 1.0 / height as f32],
        };
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera_data));

        let lines = scene_lines(scene, camera, style);
        let line_buffer = (!lines.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lines"),
                contents: bytemuck::cast_slice(&lines),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let marks = scene.edit.as_ref().map(|edit| edit_marks(edit, style, shading, overlay.scale)).unwrap_or_default();
        let mark_buffer = (!marks.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("marks"),
                contents: bytemuck::cast_slice(&marks),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let mut flat = overlay_triangles(overlay, style);
        if let Some(gizmo) = &overlay.gizmo {
            flat.extend(gizmo_triangles(gizmo, &Screen { camera, width, height, scale: overlay.scale }, style));
        }
        let overlay_buffer = (!flat.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("overlay"),
                contents: bytemuck::cast_slice(&flat),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });

        let targets = self.targets.as_ref().ok_or("the view's textures were not made")?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("view") });
        {
            let bg = linear(style.background);
            let final_view = match target {
                Target::Surface(v) => v,
                Target::Offscreen => &targets.offscreen.as_ref().ok_or("the view's textures were not made")?.resolved_view,
            };
            let (view, resolve_target) = match &targets.msaa {
                Some(msaa) => (msaa, Some(final_view)),
                None => (final_view, None),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(bg[0]), g: f64::from(bg[1]), b: f64::from(bg[2]), a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.camera_group, &[]);
            let objects = self.objects.as_ref().filter(|_| has_objects).map(|(_, group, _)| group);
            // Opaque faces first, then the grid and axes, then see-through faces over both, then edges on top.
            let faces = match shading {
                Shading::Solid | Shading::Edges => Some(&self.mesh_pipeline),
                Shading::Wireframe | Shading::XRay => None,
            };
            if let (Some(group), Some(pipeline)) = (objects, faces) {
                pass.set_pipeline(pipeline);
                self.draw_faces(&mut pass, scene, group)?;
            }
            if let Some(buffer) = &line_buffer {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..count(lines.len())?, 0..1);
            }
            if let (Some(group), Shading::XRay) = (objects, shading) {
                pass.set_pipeline(&self.xray_pipeline);
                self.draw_faces(&mut pass, scene, group)?;
            }
            if let (Some(group), true) = (objects, shading.edges()) {
                pass.set_pipeline(&self.edge_pipeline);
                for (i, instance) in scene.meshes.iter().enumerate() {
                    let Some(gpu_mesh) = self.meshes.get(&mesh_key(&instance.mesh)) else { continue };
                    let Some((edges, edge_count)) = &gpu_mesh.edges else { continue };
                    pass.set_bind_group(1, group, &[self.object_offset(i)?]);
                    pass.set_vertex_buffer(0, gpu_mesh.vertices.slice(..));
                    pass.set_index_buffer(edges.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*edge_count, 0, 0..1);
                }
            }
            if let Some(buffer) = &mark_buffer {
                pass.set_pipeline(&self.mark_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..count(marks.len())?, 0..1);
            }
            if let Some(buffer) = &overlay_buffer {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..count(flat.len())?, 0..1);
            }
        }
        Ok(encoder)
    }

    /// Draws every mesh's triangles with the pipeline already set.
    fn draw_faces(&self, pass: &mut wgpu::RenderPass<'_>, scene: &RenderScene, group: &wgpu::BindGroup) -> Result<(), String> {
        for (i, instance) in scene.meshes.iter().enumerate() {
            let Some(gpu_mesh) = self.meshes.get(&mesh_key(&instance.mesh)) else { continue };
            pass.set_bind_group(1, group, &[self.object_offset(i)?]);
            pass.set_vertex_buffer(0, gpu_mesh.vertices.slice(..));
            pass.set_index_buffer(gpu_mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..gpu_mesh.index_count, 0, 0..1);
        }
        Ok(())
    }

    /// Where mesh `i`'s slot starts in the objects buffer.
    fn object_offset(&self, i: usize) -> Result<u32, String> {
        u32::try_from(i as u64 * self.object_stride).map_err(|_| "too many objects to draw".to_owned())
    }

    fn ensure_targets(&mut self, width: u32, height: u32, offscreen: bool) {
        if self.targets.as_ref().is_some_and(|t| t.width == width && t.height == height && (!offscreen || t.offscreen.is_some())) {
            return;
        }
        let device = &self.gpu.device;
        let samples = self.gpu.samples;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = |label: &str, format, sample_count, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let msaa = (samples > 1).then(|| texture("view msaa", COLOR_FORMAT, samples, attach).create_view(&Default::default()));
        let depth = texture("depth", DEPTH_FORMAT, samples, attach).create_view(&Default::default());
        let offscreen = offscreen.then(|| {
            let resolved = texture("view", COLOR_FORMAT, 1, attach | wgpu::TextureUsages::COPY_SRC);
            let padded_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: u64::from(padded_row) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let resolved_view = resolved.create_view(&Default::default());
            Offscreen { resolved, resolved_view, readback, padded_row }
        });
        self.targets = Some(Targets { width, height, msaa, depth, offscreen });
    }

    /// Uploads meshes this renderer hasn't seen and forgets the ones the scene no longer draws. When `shading` shows
    /// edges, each mesh's edges are uploaded too.
    fn upload_meshes(&mut self, scene: &RenderScene, shading: Shading) {
        let wanted: HashMap<usize, &Arc<TriMesh>> = scene.meshes.iter().map(|m| (mesh_key(&m.mesh), &m.mesh)).collect();
        self.meshes.retain(|k, _| wanted.contains_key(k));
        let device = &self.gpu.device;
        for (key, mesh) in wanted {
            if let Some(gpu_mesh) = self.meshes.get_mut(&key) {
                if shading.edges() && gpu_mesh.edges.is_none() {
                    gpu_mesh.edges = edge_buffer(device, mesh);
                }
                continue;
            }
            let interleaved: Vec<[f32; 6]> = mesh
                .positions
                .iter()
                .zip(mesh.normals.iter().chain(std::iter::repeat(&Vec3::Y)))
                .map(|(p, n)| [p.x, p.y, p.z, n.x, n.y, n.z])
                .collect();
            let indices: Vec<u32> = drawable_triangles(mesh).flatten().copied().collect();
            let Ok(index_count) = u32::try_from(indices.len()) else { continue };
            if interleaved.is_empty() || index_count == 0 {
                continue;
            }
            let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh vertices"),
                contents: bytemuck::cast_slice(&interleaved),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh indices"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let edges = if shading.edges() { edge_buffer(device, mesh) } else { None };
            self.meshes.insert(key, GpuMesh { _mesh: Arc::clone(mesh), vertices, indices: index_buffer, index_count, edges });
        }
    }

    /// Writes each mesh's matrices and colours, one slot per mesh, into `objects`; false when there is nothing to draw.
    fn write_objects(&mut self, scene: &RenderScene, style: &Style, shading: Shading) -> bool {
        if scene.meshes.is_empty() {
            return false;
        }
        let device = &self.gpu.device;
        let needed = scene.meshes.len();
        if self.objects.as_ref().is_none_or(|(_, _, slots)| *slots < needed) {
            let slots = needed.next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("objects"),
                size: self.object_stride * slots as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("objects"),
                layout: &self.object_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<ObjectUniform>() as u64),
                    }),
                }],
            });
            self.objects = Some((buffer, group, slots));
        }
        let Some((buffer, _, _)) = self.objects.as_ref() else { return false };
        let plain = linear(style.mesh);
        let selected = linear(style.selected);
        // A selected mesh keeps a little of its own colour, so its shading still reads under the tint.
        let tinted: [f32; 3] = std::array::from_fn(|i| plain[i] + (selected[i] - plain[i]) * SELECTED_TINT);
        // Over lit faces, edges are drawn dark so they read against the faces, tinted or not; alone, they take the
        // mesh's colour, or the selection's.
        let Ok(stride) = usize::try_from(self.object_stride) else { return false };
        let mut bytes = vec![0u8; stride * needed];
        for (slot, instance) in bytes.chunks_exact_mut(stride).zip(&scene.meshes) {
            let color = if instance.selected { tinted } else { plain };
            let edge = match (shading, instance.selected) {
                (Shading::Edges, _) => linear(style.wire),
                (_, true) => selected,
                (_, false) => plain,
            };
            let data = ObjectUniform {
                model: instance.model.to_cols_array_2d(),
                normal: instance.model.inverse().transpose().to_cols_array_2d(),
                color: [color[0], color[1], color[2], 1.0],
                edge: [edge[0], edge[1], edge[2], 1.0],
            };
            slot[..std::mem::size_of::<ObjectUniform>()].copy_from_slice(bytemuck::bytes_of(&data));
        }
        self.gpu.queue.write_buffer(buffer, 0, &bytes);
        true
    }
}

/// The mesh's triangles that can be drawn: indices past the last vertex would read outside the vertex buffer, so a
/// triangle with one is left out.
fn drawable_triangles(mesh: &TriMesh) -> impl Iterator<Item = &[u32; 3]> {
    let limit = u32::try_from(mesh.positions.len()).unwrap_or(u32::MAX);
    mesh.indices.as_chunks::<3>().0.iter().filter(move |t| t.iter().all(|&i| i < limit))
}

/// Each edge of the mesh's drawable triangles once, as index pairs: an edge two triangles share is drawn once.
fn edge_indices(mesh: &TriMesh) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    for t in drawable_triangles(mesh) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let key = (a.min(b), a.max(b));
            if a != b && seen.insert(key) {
                edges.extend([key.0, key.1]);
            }
        }
    }
    edges
}

fn edge_buffer(device: &wgpu::Device, mesh: &TriMesh) -> Option<(wgpu::Buffer, u32)> {
    let edges = edge_indices(mesh);
    let count = u32::try_from(edges.len()).ok().filter(|&n| n > 0)?;
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("mesh edges"),
        contents: bytemuck::cast_slice(&edges),
        usage: wgpu::BufferUsages::INDEX,
    });
    Some((buffer, count))
}

/// Which mesh an `Arc` holds: its address, which stays the same for as long as the renderer holds a clone of it.
fn mesh_key(mesh: &Arc<TriMesh>) -> usize {
    Arc::as_ptr(mesh) as usize
}

fn count(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "too much to draw in one frame".to_owned())
}

/// Waits for the copy and answers the pixels, without the padding each row had for the copy.
fn read_back(device: &wgpu::Device, width: u32, height: u32, targets: &Offscreen) -> Result<Image, String> {
    let slice = targets.readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).map_err(|e| format!("the GPU stopped while drawing: {e}"))?;
    rx.recv().map_err(|_| "the GPU never finished the frame".to_owned())?.map_err(|e| format!("the frame could not be read back: {e}"))?;
    let row = width as usize * 4;
    let mut rgba = Vec::with_capacity(row * height as usize);
    {
        let mapped = slice.get_mapped_range().map_err(|e| format!("the frame could not be read back: {e}"))?;
        for line in mapped.chunks(targets.padded_row as usize).take(height as usize) {
            rgba.extend_from_slice(&line[..row]);
        }
    }
    targets.readback.unmap();
    Ok(Image { width, height, rgba })
}

/// sRGB to linear, for colours the shaders blend before the sRGB target encodes them again.
fn linear(c: Rgb) -> [f32; 3] {
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    })
}

/// Edit mode's marks on the edited mesh, in the world: the selected faces tinted, every edge (seams wider and in their
/// own colour), and the vertices or face centres the pointer picks, each selected one larger and in the selection
/// colour, drawn after the others so it shows over them.
fn edit_marks(edit: &EditOverlay, style: &Style, shading: Shading, scale: f32) -> Vec<MarkVertex> {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let mesh = &edit.mesh;
    let covered = mesh.cover(&edit.selected);
    let world = |p: Vec3| edit.model.transform_point3(p).to_array();
    // Over lit faces, marks are drawn dark so they read against them; with no faces drawn, in the mesh's colour.
    let plain = match shading {
        Shading::Solid | Shading::Edges => rgba(style.wire, 1.0),
        Shading::Wireframe | Shading::XRay => rgba(style.mesh, 1.0),
    };
    let picked = rgba(style.selected, 1.0);
    let mut out = Vec::new();
    let tint = rgba(style.selected, FACE_TINT);
    for f in &covered.faces {
        for corner in mesh.face_triangles(*f).into_iter().flatten() {
            let p = world(corner);
            out.push(MarkVertex { position: p, other: p, offset: [0.0, 0.0], color: tint });
        }
    }
    let seam = rgba(style.seam, 1.0);
    // Plain edges first, then seams, then selected edges, so each shows over the ones before.
    let mut edges: Vec<(u8, [f32; 3], [f32; 3])> = mesh
        .edges()
        .filter_map(|e| {
            let [a, b] = mesh.edge_verts(e)?;
            let rank = if covered.edges.contains(&e) { 2 } else { u8::from(mesh.is_seam(e)) };
            Some((rank, world(mesh.position(a)?), world(mesh.position(b)?)))
        })
        .collect();
    edges.sort_by_key(|(rank, _, _)| *rank);
    for (rank, a, b) in edges {
        let (width, color) = match rank {
            2 => (SELECTED_EDGE_WIDTH, picked),
            1 => (SEAM_EDGE_WIDTH, seam),
            _ => (EDGE_WIDTH, plain),
        };
        let h = width * scale / 2.0;
        let corner = |position, other, across: f32| MarkVertex { position, other, offset: [across, 0.0], color };
        // The far end's sides are mirrored, since across is measured from the other end.
        let (a_up, a_down, b_up, b_down) = (corner(a, b, h), corner(a, b, -h), corner(b, a, -h), corner(b, a, h));
        out.extend([a_up, a_down, b_up, a_down, b_down, b_up]);
    }
    let mut points: Vec<(bool, [f32; 3])> = match edit.kind {
        ElementKind::Vertex => mesh.verts().filter_map(|v| Some((covered.vertices.contains(&v), world(mesh.position(v)?)))).collect(),
        ElementKind::Face => mesh.faces().filter_map(|f| Some((covered.faces.contains(&f), world(mesh.face_center(f)?)))).collect(),
        ElementKind::Edge => Vec::new(),
    };
    points.sort_by_key(|(on, _)| *on);
    for (on, p) in points {
        let (size, color) = if on { (SELECTED_POINT_SIZE, picked) } else { (POINT_SIZE, plain) };
        let h = size * scale / 2.0;
        let corner = |x: f32, y: f32| MarkVertex { position: p, other: p, offset: [x * h, y * h], color };
        out.extend([corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]);
    }
    out
}

fn rgba(c: Rgb, alpha: f32) -> [f32; 4] {
    let l = linear(c);
    [l[0], l[1], l[2], alpha]
}

/// The ground grid, its X and Z axes, and a cross for each empty. The grid's spacing follows the camera's distance in
/// steps of ten, so it stays readable from a millimetre to a kilometre.
fn scene_lines(scene: &RenderScene, camera: &OrbitCamera, style: &Style) -> Vec<LineVertex> {
    let mut out = Vec::new();
    let mut line = |a: Vec3, b: Vec3, color: [f32; 4]| {
        out.push(LineVertex { position: a.to_array(), color });
        out.push(LineVertex { position: b.to_array(), color });
    };
    let step = 10f32.powf((camera.distance * 0.1).max(1e-3).log10().floor());
    let cx = (camera.target.x / step).round() * step;
    let cz = (camera.target.z / step).round() * step;
    let half = step * GRID_LINES as f32;
    let grid = rgba(style.grid, 1.0);
    for i in -GRID_LINES..=GRID_LINES {
        let x = cx + i as f32 * step;
        let z = cz + i as f32 * step;
        if x.abs() > step * 0.01 {
            line(Vec3::new(x, 0.0, cz - half), Vec3::new(x, 0.0, cz + half), grid);
        }
        if z.abs() > step * 0.01 {
            line(Vec3::new(cx - half, 0.0, z), Vec3::new(cx + half, 0.0, z), grid);
        }
    }
    line(Vec3::new(cx - half, 0.0, 0.0), Vec3::new(cx + half, 0.0, 0.0), rgba(style.axis_x, 1.0));
    line(Vec3::new(0.0, 0.0, cz - half), Vec3::new(0.0, 0.0, cz + half), rgba(style.axis_z, 1.0));
    let empty = rgba(style.empty, 1.0);
    let selected = rgba(style.selected, 1.0);
    for e in &scene.empties {
        let color = if e.selected { selected } else { empty };
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            line(e.model.transform_point3(-axis * 0.5), e.model.transform_point3(axis * 0.5), color);
        }
        if e.selected {
            outline_box(&mut line, &e.model, Vec3::splat(-0.5), Vec3::splat(0.5), selected);
        }
    }
    // The selection is shown by shape as well as by colour: each selected mesh's bounding box is outlined.
    for m in scene.meshes.iter().filter(|m| m.selected) {
        if let Some((lo, hi)) = m.mesh.bounds() {
            outline_box(&mut line, &m.model, lo, hi, selected);
        }
    }
    out
}

/// The twelve edges of the box from `lo` to `hi` in object space, placed in the world by `model`.
fn outline_box(line: &mut impl FnMut(Vec3, Vec3, [f32; 4]), model: &glam::Mat4, lo: Vec3, hi: Vec3, color: [f32; 4]) {
    let corner = |i: usize| {
        model.transform_point3(Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        ))
    };
    for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
        line(corner(a), corner(b), color);
    }
}

/// The pen test's strokes as triangles: a ribbon as wide as the pressure, and a short mark at each sample that leans
/// the way the pen leans, longer the further it leans.
fn overlay_triangles(overlay: &Overlay<'_>, style: &Style) -> Vec<OverlayVertex> {
    let mut out = Vec::new();
    let scale = if overlay.scale.is_finite() && overlay.scale > 0.0 { overlay.scale } else { 1.0 };
    let ribbon = rgba(style.stroke, 0.9);
    let mark = rgba(style.tilt, 0.9);
    let mut quad = |a: glam::Vec2, b: glam::Vec2, half_a: f32, half_b: f32, color: [f32; 4]| {
        let dir = (b - a).normalize_or_zero();
        if dir == glam::Vec2::ZERO {
            return;
        }
        let n = glam::Vec2::new(-dir.y, dir.x);
        let corners = [a + n * half_a, a - n * half_a, b + n * half_b, b - n * half_b];
        for i in [0, 1, 2, 2, 1, 3] {
            out.push(OverlayVertex { position: corners[i].to_array(), color });
        }
    };
    for stroke in overlay.strokes {
        let width = |p: &crate::StrokePoint| (0.5 + 6.0 * p.pressure.clamp(0.0, 1.0)) * scale;
        for pair in stroke.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            quad(glam::Vec2::new(a.x, a.y), glam::Vec2::new(b.x, b.y), width(a), width(b), ribbon);
        }
        for p in stroke.iter().step_by(4) {
            let Some((tx, ty)) = p.tilt else { continue };
            let lean = glam::Vec2::new(tx.to_radians().tan(), ty.to_radians().tan()).clamp_length_max(4.0);
            let at = glam::Vec2::new(p.x, p.y);
            quad(at, at + lean * 12.0 * scale, 0.6 * scale, 0.6 * scale, mark);
        }
    }
    // The knife line, with a square at each end so it reads by shape against the mesh as well as by colour.
    if let Some([from, to]) = overlay.knife {
        let cut = rgba(style.selected, 1.0);
        quad(from, to, 1.5 * scale, 1.5 * scale, cut);
        let h = 4.0 * scale;
        for at in [from, to] {
            let left = at - glam::Vec2::new(h, 0.0);
            quad(left, at + glam::Vec2::new(h, 0.0), h, h, cut);
        }
    }
    out
}

/// The handles as triangles on screen: each axis in its own colour and the one being dragged in the selection colour,
/// with an arrowhead on the move handles and a square on the scale handles, so they read by shape as well as colour.
fn gizmo_triangles(gizmo: &Gizmo, screen: &Screen<'_>, style: &Style) -> Vec<OverlayVertex> {
    let mut out = Vec::new();
    let scale = if screen.scale.is_finite() && screen.scale > 0.0 { screen.scale } else { 1.0 };
    let mut tri = |points: [glam::Vec2; 3], color: [f32; 4]| {
        out.extend(points.map(|p| OverlayVertex { position: p.to_array(), color }));
    };
    for (handle, points) in gizmo.shapes(screen) {
        let hot = gizmo.hot == Some(handle);
        let color = match (hot, handle) {
            (true, _) => rgba(style.selected, 1.0),
            (false, Handle::Axis(0)) => rgba(style.axis_x, 1.0),
            (false, Handle::Axis(1)) => rgba(style.axis_y, 1.0),
            (false, Handle::Axis(_)) => rgba(style.axis_z, 1.0),
            (false, Handle::Centre) => rgba(style.empty, 1.0),
        };
        let half = if hot { 2.5 } else { 1.5 } * scale;
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let dir = (b - a).normalize_or_zero();
            if dir == glam::Vec2::ZERO {
                continue;
            }
            let n = glam::Vec2::new(-dir.y, dir.x) * half;
            tri([a + n, a - n, b + n], color);
            tri([b + n, a - n, b - n], color);
        }
        let (Handle::Axis(_), &[start, end]) = (handle, &points[..]) else { continue };
        let dir = (end - start).normalize_or_zero();
        let n = glam::Vec2::new(-dir.y, dir.x);
        match gizmo.tool {
            Tool::Move => {
                let (length, width) = (14.0 * scale, 6.0 * scale);
                tri([end + dir * length, end + n * width, end - n * width], color);
            }
            Tool::Scale => {
                let h = 5.0 * scale;
                let corners = [end + (dir + n) * h, end + (dir - n) * h, end + (-dir + n) * h, end + (-dir - n) * h];
                tri([corners[0], corners[1], corners[2]], color);
                tri([corners[2], corners[1], corners[3]], color);
            }
            Tool::Select | Tool::Rotate | Tool::Knife => {}
        }
    }
    out
}
