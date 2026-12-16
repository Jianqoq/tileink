//! World-space error and distance are measured independently of the
//! primary camera frustum so offscreen occluders remain available.
use super::super::super::{LodChain, Mesh};
use super::{Result, invalid};
use glam::{Mat4, Vec3};
use std::rc::Rc;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayLod {
    pub origin: Vec3,
    pub max_distance: f32,
    /// Allowed world-space error per unit distance from the bounds.
    pub error_per_meter: f32,
    /// Decoded page bytes per virtual mesh. Roots always stay available.
    pub page_budget: usize,
}
impl Default for RayLod {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            max_distance: f32::INFINITY,
            error_per_meter: 0.,
            page_budget: usize::MAX,
        }
    }
}
type Choice<'a> = (&'a Mesh, Option<Rc<Mesh>>);
impl RayLod {
    pub(super) fn validate(self) -> Result<()> {
        if !self.origin.is_finite()
            || self.max_distance.is_nan()
            || self.max_distance < 0.
            || !self.error_per_meter.is_finite()
            || self.error_per_meter < 0.
        {
            return Err(invalid("invalid ray LOD parameters"));
        }
        Ok(())
    }
    pub(super) fn select<'a>(
        self,
        chain: &'a LodChain<'a>,
        model: Mat4,
        visited: &mut rustc_hash::FxHashMap<usize, Rc<Mesh>>,
    ) -> Result<Option<Choice<'a>>> {
        super::update::validate(model)?;
        let [lo, hi] = if let Some(stream) = chain.stream {
            stream
                .bounds
                .get()
                .ok_or_else(|| invalid("missing posed bounds"))?
        } else {
            chain.bounds.extents().map(Vec3::from)
        };
        let center = model.transform_point3((lo + hi) * 0.5);
        let half = (hi - lo) * 0.5;
        let axes = [model.x_axis, model.y_axis, model.z_axis].map(|v| v.truncate().abs());
        let ext = axes[0] * half.x + axes[1] * half.y + axes[2] * half.z;
        let distance = ((self.origin - center).abs() - ext)
            .max(Vec3::ZERO)
            .length();
        if distance > self.max_distance {
            return Ok(None);
        }
        if chain.stream.is_some() {
            return Ok(Some((chain.original, None)));
        }
        // Frobenius norm also bounds sheared and non-uniform instances.
        let scale = axes.iter().map(|a| a.length_squared()).sum::<f32>().sqrt();
        let tolerance = distance * self.error_per_meter / scale;
        let mesh = chain
            .levels
            .iter()
            .rev()
            .find(|(_, e)| *e <= tolerance)
            .map_or(chain.original, |(m, _)| *m);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(s) = mesh.stream() {
            let page = s.ray_mesh(&mesh.context, tolerance, self.page_budget, visited)?;
            return Ok(Some((mesh, page)));
        }
        Ok(Some((mesh, None)))
    }
}
