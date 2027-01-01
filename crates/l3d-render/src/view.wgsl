// Loki 3D's viewport shaders: shaded meshes, lines (the ground grid, axes and empties) and the flat overlay drawn
// over the scene in pixels (the pen test's strokes). Colours arrive linear; the target is sRGB.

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
@fragment
fn mesh_fs(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let v = normalize(camera.eye.xyz - in.world);
    let facing = max(dot(n, v), 0.0);
    let sky = 0.5 + 0.5 * n.y;
    let rim = pow(1.0 - facing, 3.0);
    let lit = object.color.rgb * (0.18 + 0.62 * facing + 0.2 * sky) + vec3<f32>(rim * 0.08);
    return vec4<f32>(lit, 1.0);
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

// The overlay is given in pixels from the view's top left corner.
@vertex
fn overlay_vs(@location(0) position: vec2<f32>, @location(1) color: vec4<f32>) -> LineOut {
    var out: LineOut;
    let ndc = vec2<f32>(position.x * camera.screen.z * 2.0 - 1.0, 1.0 - position.y * camera.screen.w * 2.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    return out;
}
