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
    cone_spread: f32,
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
            cone_spread: (0.5 * view.vertical_fov).tan() / (0.5 * size[1] as f32),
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
        let budget = match Bounds::from_extents(extent).posed_scale(self.vp * model, self.size) {
            Some(scale) if scale.is_finite() && scale > 0. => self.tolerance / scale,
            Some(_) => 0.,
            None => self.cone_allowance(model, extent),
        };
        if budget.is_finite() { budget } else { 0. }
    }

    // Use the nearest point of the camera-space box for the nominal
    // one-pixel cone. The length of any reflected path is at least this
    // distance. This is a residency estimate, not a bound on magnification
    // by curved reflectors or refractive interfaces.
    fn cone_allowance(&self, model: Mat4, extent: [Vec3; 2]) -> f32 {
        let m = self.view * model;
        let center = m.transform_point3(0.5 * (extent[1] + extent[0]));
        let half = 0.5 * (extent[1] - extent[0]);
        let [a, b, c] = [m.x_axis, m.y_axis, m.z_axis].map(glam::Vec4::truncate);
        let radius = a.abs() * half.x + b.abs() * half.y + c.abs() * half.z;
        let distance = (center.abs() - radius).max(Vec3::ZERO).length();
        // The largest eigenvalue of A^T A is bounded by both its trace
        // and its maximum absolute row sum. The latter is tight for a
        // rotated scale, while the former can be tighter with shear.
        let (x, y, z) = (a.length_squared(), b.length_squared(), c.length_squared());
        let (xy, xz, yz) = (a.dot(b).abs(), a.dot(c).abs(), b.dot(c).abs());
        let gain = (x + xy + xz)
            .max(y + xy + yz)
            .max(z + xz + yz)
            .min(x + y + z)
            .sqrt()
            * (1. + 32. * f32::EPSILON);
        let width = distance * self.cone_spread;
        if gain > 0. && gain.is_finite() && width.is_finite() {
            self.tolerance * width / gain
        } else {
            0.
        }
    }
}
