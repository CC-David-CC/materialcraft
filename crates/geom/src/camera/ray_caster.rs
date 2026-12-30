//! Camera rays for a whole frame.

use glam::{Mat4, Vec2, Vec3, Vec4};

use super::{OrbitCamera, Ray};

/// The rays of one camera at one aspect ratio: the inverse view-projection, the eye and the
/// forward direction are worked out once, so a frame does not redo them for every pixel.
#[derive(Clone, Copy, Debug)]
pub struct RayCaster {
    inverse: Mat4,
    eye: Vec3,
    forward: Vec3,
}

impl RayCaster {
    pub fn new(camera: &OrbitCamera, aspect: f32) -> RayCaster {
        RayCaster { inverse: camera.view_proj(aspect).inverse(), eye: camera.eye(), forward: camera.forward() }
    }

    /// The camera's [`OrbitCamera::eye`].
    pub fn eye(&self) -> Vec3 {
        self.eye
    }

    /// The camera's [`OrbitCamera::forward`].
    pub fn forward(&self) -> Vec3 {
        self.forward
    }

    /// Ray through a viewport point given in normalized device coordinates (-1..1, y up).
    pub fn ray(&self, ndc: Vec2) -> Ray {
        let a = self.inverse * Vec4::new(ndc.x, ndc.y, 0.0, 1.0);
        let b = self.inverse * Vec4::new(ndc.x, ndc.y, 1.0, 1.0);
        let (a, b) = (a.truncate() / a.w, b.truncate() / b.w);
        Ray { origin: a, dir: (b - a).try_normalize().unwrap_or(self.forward) }
    }
}
