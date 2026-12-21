//! Screen-space error applies to the entire motion envelope. Full detail is
//! still needed for near-plane crossings. Offscreen objects are retained for
//! secondary visibility and receive an angular bound from the eye.

use super::{NativeError, Vec3, invalid};
use crate::native::scene3d::{Mat4, View, visibility::Bounds};

/// Projection and tolerance shared by residency planning and rendering.
/// Use the same viewport, transforms and motion envelope for both.
#[derive(Clone, Copy)]
pub struct PoseView {
    vp: Mat4,
    view: Mat4,
    size: [u32; 2],
    focal: f32,
    tolerance: f32,
}

impl PoseView {
    /// Zero pixels requests original geometry.
    /// # Errors
    /// Returns an error on invalid projection, extent or tolerance.
    pub fn new(view: View, size: [u32; 2], tolerance: f32) -> Result<Self, NativeError> {
        if size.contains(&0) || !(tolerance >= 0. && tolerance.is_finite()) {
            return Err(invalid("invalid pose projection"));
        }
        Ok(Self {
            vp: view.matrices(size)?,
            view: view.camera,
            size,
            tolerance,
            focal: 0.5 * size[1] as f32 / (0.5 * view.vertical_fov).tan(),
        })
    }

    /// Allowable deviation in local units for this placement. Pass bounds
    /// containing every posed vertex. Use the minimum across all placements
    /// and views that will share one resident vertex stream.
    #[must_use]
    pub fn allowance(&self, model: Mat4, extent: [Vec3; 2]) -> f32 {
        if self.tolerance == 0.
            || !model.is_finite()
            || !extent[0].is_finite()
            || !extent[1].is_finite()
            || !extent[1].cmpge(extent[0]).all()
        {
            return 0.;
        }
        let scale = Bounds::from_extents(extent)
            .posed_scale(self.vp * model, self.size)
            .unwrap_or_else(|| self.angular_scale(model, extent));
        if scale > 0. && scale.is_finite() {
            self.tolerance / scale
        } else {
            0.
        }
    }

    fn angular_scale(&self, model: Mat4, extent: [Vec3; 2]) -> f32 {
        let m = self.view * model;
        let center = m.transform_point3(0.5 * (extent[1] + extent[0]));
        let half = 0.5 * (extent[1] - extent[0]);
        let [x, y, z] = [m.x_axis, m.y_axis, m.z_axis].map(|a| a.truncate().abs());
        let distance = (center.abs() - x * half.x - y * half.y - z * half.z)
            .max(Vec3::ZERO)
            .length();
        let gain = (x.length_squared() + y.length_squared() + z.length_squared()).sqrt();
        if distance > 0. {
            self.focal * gain / distance
        } else {
            f32::INFINITY
        }
    }
}
