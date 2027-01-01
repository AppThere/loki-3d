//! The viewport's camera: it circles a point it looks at, the way a 3D view turns around the thing being made.

use glam::{Mat4, Vec3};

/// Pitch stops this far short of straight up or down, so the view never flips over the pole.
const MAX_PITCH: f32 = 1.55;
/// The closest and farthest the camera goes from the point it looks at, in metres.
const MIN_DISTANCE: f32 = 0.001;
const MAX_DISTANCE: f32 = 100_000.0;
/// Radians turned per pixel dragged.
const ORBIT_PER_PIXEL: f32 = 0.008;

/// A camera that looks at [`target`](Self::target) from [`distance`](Self::distance) away, turned [`yaw`](Self::yaw)
/// about the up axis and tipped [`pitch`](Self::pitch) above the ground. Y is up, as everywhere in Loki 3D.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    /// Radians about Y; 0 looks down −Z from the +Z side.
    pub yaw: f32,
    /// Radians above the ground plane.
    pub pitch: f32,
    /// The vertical field of view, in radians.
    pub fov_y: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self { target: Vec3::ZERO, distance: 6.0, yaw: 0.6, pitch: 0.45, fov_y: 45f32.to_radians() }
    }
}

impl OrbitCamera {
    /// Where the camera is.
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(cp * sy, sp, cp * cy)
    }

    /// World space to the camera's space.
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    /// World space to clip space, for a view `aspect` wide for each unit high. Depth runs 0 to 1, as wgpu's does.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let near = (self.distance * 0.01).max(MIN_DISTANCE * 0.1);
        let far = self.distance * 1000.0;
        Mat4::perspective_rh(self.fov_y, aspect.max(1e-3), near, far) * self.view()
    }

    /// Turns the camera around its target for a drag of `dx`, `dy` pixels: sideways turns it about the up axis, and
    /// up and down tips it, short of the poles.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * ORBIT_PER_PIXEL;
        self.pitch = (self.pitch + dy * ORBIT_PER_PIXEL).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Turns the camera by angles in radians, as a command gives them.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw += yaw;
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Slides the camera and its target across the view for a drag of `dx`, `dy` pixels in a view `height` pixels
    /// high, so the point under the pointer stays under it at the target's depth.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let per_pixel = 2.0 * self.distance * (self.fov_y / 2.0).tan() / height.max(1.0);
        let forward = (self.target - self.eye()).normalize_or_zero();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward);
        self.target += (-right * dx + up * dy) * per_pixel;
    }

    /// Moves the camera nearer its target (`factor` below 1) or farther away (above 1). It never reaches the target.
    pub fn dolly(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        }
    }

    /// Looks at a sphere around `center` with `radius` so it fills most of a view `aspect` wide for each unit high,
    /// keeping the direction the camera looks from.
    pub fn frame(&mut self, center: Vec3, radius: f32, aspect: f32) {
        let half_y = self.fov_y / 2.0;
        let half_x = (half_y.tan() * aspect.max(1e-3)).atan();
        let half = half_y.min(half_x);
        self.target = center;
        self.distance = (radius.max(MIN_DISTANCE) / half.sin() * 1.15).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }
}
