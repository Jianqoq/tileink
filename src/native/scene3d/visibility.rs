//! Conservative homogeneous clipping and projected geometric error.
//! Bounds include every LOD, so switching levels cannot remove the object.
use super::{Mat4, Mesh, NativeError, Vec3, Vertex, invalid};
use glam::Vec4;

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    min: Vec3,
    max: Vec3,
}
impl Bounds {
    pub(super) const fn extents(self) -> [[f32; 3]; 2] {
        [self.min.to_array(), self.max.to_array()]
    }

    pub(super) fn from_indexed(vertices: &[Vertex], indices: &[u32]) -> Self {
        let mut bounds = Self {
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
        };
        for &index in indices {
            let p = Vec3::from(vertices[index as usize].position);
            bounds.min = bounds.min.min(p);
            bounds.max = bounds.max.max(p);
        }
        bounds
    }

    // Support of a transformed box along a clip plane. The tolerance scales
    // with the magnitudes before cancellation. Retain ambiguous edge cases.
    fn maximum(self, plane: Vec4) -> f32 {
        let p = plane.truncate();
        let hi = (self.min * p).max(self.max * p);
        let value = hi.element_sum() + plane.w;
        let roundoff = 8. * f32::EPSILON * (hi.abs().element_sum() + plane.w.abs() + 1.);
        value + roundoff
    }

    pub(super) fn outside(self, transform: Mat4) -> bool {
        let rows = transform.transpose();
        let [x, y, z, w] = [rows.x_axis, rows.y_axis, rows.z_axis, rows.w_axis];
        [w + x, w - x, w + y, w - y, z, w - z]
            .into_iter()
            .any(|p| self.maximum(p) < 0.)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }
    // None means completely outside one plane. Some(infinity) means
    // potentially visible but too close to the eye to safely simplify.
    pub(super) fn projected_scale(self, transform: Mat4, size: [u32; 2]) -> Option<f32> {
        let rows = transform.transpose();
        let [x, y, z, w] = [rows.x_axis, rows.y_axis, rows.z_axis, rows.w_axis];
        if self.outside(transform) {
            return None;
        }
        let nearest = -self.maximum(-w);
        if nearest <= 0. || self.maximum(-z) >= 0. || !transform.is_finite() {
            return Some(f32::INFINITY);
        }
        // Bound the derivative of the perspective divide over the entire
        // box, including its off-axis term. The row norm bound accounts for
        // shear and nonuniform (even negative) scale in the model matrix.
        let pixel_slope = |axis: Vec4, pixels: u32| {
            let ndc = self.maximum(axis).max(self.maximum(-axis)) / nearest;
            f32::midpoint(axis.truncate().length(), ndc * w.truncate().length()) * pixels as f32
                / nearest
        };
        let scale = pixel_slope(x, size[0]).hypot(pixel_slope(y, size[1]));
        Some(if scale.is_finite() {
            scale
        } else {
            f32::INFINITY
        })
    }
}

/// Immutable geometry levels, ordered from the original to the coarsest.
/// Supply an upper bound on the deviation from the original in mesh units.
pub struct LodChain<'a> {
    pub(super) original: &'a Mesh,
    pub(super) previous: Option<&'a super::deform::Stream>,
    pub(super) stream: Option<&'a super::deform::Stream>,
    pub(super) levels: Vec<(&'a Mesh, f32)>,
    pub(super) bounds: Bounds,
}
impl<'a> LodChain<'a> {
    #[must_use]
    pub const fn new(original: &'a Mesh) -> Self {
        Self {
            original,
            previous: None,
            stream: None,
            levels: Vec::new(),
            bounds: original.bounds,
        }
    }

    /// Bind the same GPU pose to every PBR stage. Rest-pose bounds and LOD
    /// errors do not describe moving joints, so keep full detail for this draw.
    /// # Errors
    /// The stream must match the mesh's vertex count and device.
    pub fn with_stream(
        mut self,
        stream: &'a super::deform::Stream,
        previous: Option<&'a super::deform::Stream>,
    ) -> Result<Self, NativeError> {
        if self.original.vertices != stream.count
            || !self.original.context.shares_device(&stream.image.context)
        {
            return Err(invalid("incompatible deformation stream"));
        }
        if previous.is_some_and(|p| {
            p.count != stream.count || !self.original.context.shares_device(&p.image.context)
        }) {
            return Err(invalid("incompatible prior pose"));
        }
        self.stream = Some(stream);
        self.previous = previous;
        Ok(self)
    }
    /// # Errors
    /// Meshes must share a device. Each level reduces the triangle count and
    /// has a strictly larger, finite object-space error bound.
    pub fn push(&mut self, mesh: &'a Mesh, error: f32) -> Result<(), NativeError> {
        let (previous, last) = self.levels.last().copied().unwrap_or((self.original, 0.));
        if !(self
            .original
            .context
            .adapter
            .same_device(&mesh.context.adapter)
            && self.original.extended == mesh.extended
            && error.is_finite()
            && error > last
            && mesh.count < previous.count)
        {
            return Err(invalid("invalid mesh LOD sequence or device"));
        }
        self.bounds.min = self.bounds.min.min(mesh.bounds.min);
        self.bounds.max = self.bounds.max.max(mesh.bounds.max);
        self.levels.push((mesh, error));
        Ok(())
    }

    pub(super) fn select(
        &self,
        model: Mat4,
        camera: Mat4,
        shadow: Option<Mat4>,
        size: [u32; 2],
        tolerance: f32,
    ) -> Option<&'a Mesh> {
        if self.stream.is_some() {
            return Some(self.original);
        }
        let visible = self.bounds.projected_scale(camera * model, size);
        let caster = shadow.and_then(|m| self.bounds.projected_scale(m * model, size));
        let scale = match (visible, caster) {
            (None, None) => return None,
            (Some(s), None) | (None, Some(s)) => s,
            (Some(a), Some(b)) => a.max(b),
        };
        // Use the stricter of camera and light error. A culled camera object
        // may still be the closest caster for a visible receiver.
        let level = self
            .levels
            .iter()
            .rev()
            .find(|(_, error)| scale * error <= tolerance);
        Some(level.map_or(self.original, |(mesh, _)| *mesh))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn near_plane_crossings_keep_detail_and_nonuniform_scaling_is_conservative() {
        let bounds = Bounds {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        };
        let size = [200, 100];
        assert_eq!(
            bounds.projected_scale(Mat4::IDENTITY, size),
            Some(f32::INFINITY)
        );
        let m = Mat4::from_translation(Vec3::new(0., 0., 0.6))
            * Mat4::from_scale(Vec3::new(-2., 0.5, 0.4));
        let scale = bounds.projected_scale(m, size);
        assert!(scale.is_some_and(|s| (200.0..210.0).contains(&s)));
        let edge = Mat4::from_translation(Vec3::new(2., 0., 0.)) * m;
        assert!(bounds.projected_scale(edge, size).is_some());
        let outside = Mat4::from_translation(Vec3::new(0.01, 0., 0.)) * edge;
        assert!(bounds.projected_scale(outside, size).is_none());
    }
}
