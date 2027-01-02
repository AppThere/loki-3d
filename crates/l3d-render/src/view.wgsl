// Loki 3D's viewport shaders: shaded meshes (solid or see-through) and their edges, lines (the ground grid, axes and empties), Edit mode's marks and the
// flat overlay drawn over the scene in pixels (the pen test's strokes). Colours arrive linear; the target is sRGB.

struct Camera {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // Width and height of the view in pixels, then 1/width and 1/height.
    screen: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;

struct Object {
    model: mat4x4<f32>,
    // The inverse transpose of the model matrix, for normals under non-uniform scale.
    normal: mat4x4<f32>,
    color: vec4<f32>,
    // The colour of the mesh's edges, when the shading draws them.
    edge: vec4<f32>,
};

@group(1) @binding(0) var<uniform> object: Object;

struct MeshOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) world: vec3<f32>,
};

@vertex
fn mesh_vs(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> MeshOut {
    let world = object.model * vec4<f32>(position, 1.0);
    var out: MeshOut;
    out.position = camera.view_proj * world;
    out.world = world.xyz;
    out.normal = (object.normal * vec4<f32>(normal, 0.0)).xyz;
    return out;
}

// A neutral studio light that reads form well while modelling: a light at the eye, a sky above and a faint rim.
// Back faces (seen only through see-through shading) are lit as if they faced the eye.
fn lit(in: MeshOut) -> vec3<f32> {
    let v = normalize(camera.eye.xyz - in.world);
    var n = normalize(in.normal);
    if dot(n, v) < 0.0 {
        n = -n;
    }
    let facing = max(dot(n, v), 0.0);
    let sky = 0.5 + 0.5 * n.y;
    let rim = pow(1.0 - facing, 3.0);
    return object.color.rgb * (0.18 + 0.62 * facing + 0.2 * sky) + vec3<f32>(rim * 0.08);
}

@fragment
fn mesh_fs(in: MeshOut) -> @location(0) vec4<f32> {
    return vec4<f32>(lit(in), 1.0);
}

// How much of a see-through face's colour covers what is behind it.
const XRAY_COVER: f32 = 0.35;

@fragment
fn xray_fs(in: MeshOut) -> @location(0) vec4<f32> {
    return vec4<f32>(lit(in), XRAY_COVER);
}

struct LineOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn line_vs(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> LineOut {
    var out: LineOut;
    out.position = camera.view_proj * vec4<f32>(position, 1.0);
    out.color = color;
    return out;
}

@fragment
fn line_fs(in: LineOut) -> @location(0) vec4<f32> {
    return in.color;
}

// Edges are pulled toward the eye by this share of their depth, so they win over the faces they lie on without
// showing through faces in front of them.
const EDGE_PULL: f32 = 3e-5;

@vertex
fn edge_vs(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> LineOut {
    var out: LineOut;
    var clip = camera.view_proj * (object.model * vec4<f32>(position, 1.0));
    clip.z = clip.z - EDGE_PULL * clip.w;
    out.position = clip;
    out.color = object.edge;
    return out;
}

// The overlay is given in pixels from the view's top left corner.
@vertex
fn overlay_vs(@location(0) position: vec2<f32>, @location(1) color: vec4<f32>) -> LineOut {
    var out: LineOut;
    let ndc = vec2<f32>(position.x * camera.screen.z * 2.0 - 1.0, 1.0 - position.y * camera.screen.w * 2.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    return out;
}

// Edit mode's marks (vertices, face centres, edges and the tint on selected faces) are pulled toward the eye a little
// further than edges, so they win over the faces they lie on without showing through faces in front of them.
const MARK_PULL: f32 = 5e-5;

// A corner of a mark: `position` in the world, pushed `offset` pixels across the screen. For a point, `other` is the
// point itself and the offset is taken as it is; for a stroke of a line, `other` is the line's other end, and the
// offset is taken as pixels across the line (x) and along it, away from the other end (y).
@vertex
fn mark_vs(@location(0) position: vec3<f32>, @location(1) other: vec3<f32>, @location(2) offset: vec2<f32>, @location(3) color: vec4<f32>) -> LineOut {
    var clip = camera.view_proj * vec4<f32>(position, 1.0);
    let far = camera.view_proj * vec4<f32>(other, 1.0);
    let half = camera.screen.xy * 0.5;
    var shift = offset;
    if clip.w > 1e-6 && far.w > 1e-6 {
        let d = (far.xy / far.w - clip.xy / clip.w) * half;
        if dot(d, d) > 1e-8 {
            let along = normalize(d);
            let across = vec2<f32>(-along.y, along.x);
            shift = across * offset.x - along * offset.y;
        }
    }
    clip.x = clip.x + shift.x / half.x * clip.w;
    clip.y = clip.y + shift.y / half.y * clip.w;
    clip.z = clip.z - MARK_PULL * clip.w;
    var out: LineOut;
    out.position = clip;
    out.color = color;
    return out;
}
