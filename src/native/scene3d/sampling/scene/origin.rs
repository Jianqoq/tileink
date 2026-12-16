//! Keep CPU-authored absolute coordinates in FP64 until the camera cell
//! is removed. Animated objects can instead keep split positions on device.
use super::{Result, invalid};
use glam::{DMat4, DVec3, Mat4};

/// A common origin for instance rows, camera matrices and primary hits.
/// A snapped cell prevents frequent rebases and preserves temporal history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneOrigin(DVec3);

fn split(v: DVec3) -> Result<[[f32; 4]; 2]> {
    let hi = v.as_vec3();
    let lo = (v - hi.as_dvec3()).as_vec3();
    if !hi.is_finite() || !lo.is_finite() {
        return Err(invalid("world coordinate out of range"));
    }
    Ok([hi.extend(0.).to_array(), lo.extend(0.).to_array()])
}
impl SceneOrigin {
    /// Snap the camera to a nearby world grid point, in scene units.
    /// # Errors
    /// Rejects nonfinite coordinates and nonpositive or unrepresentable cells.
    pub fn near(camera: DVec3, cell: f64) -> Result<Self> {
        if !cell.is_normal() || cell <= 0. {
            return Err(invalid("invalid world cell"));
        }
        let center = (camera / cell).round() * cell;
        split(center)?;
        Ok(Self(center))
    }
    #[must_use]
    pub const fn center(self) -> DVec3 {
        self.0
    }
    pub(super) fn constants(self, authored: Self, first: bool) -> Result<[u32; 12]> {
        let [mut hi, lo] = split(self.0)?;
        hi[3] = f32::from_bits(u32::from(first));
        // Subtract once in f64 instead of adding each initial f32 position
        // to a much larger residual. Only needed until a slot becomes valid.
        let offset = (authored.0 - self.0).as_vec3().extend(0.);
        Ok(bytemuck::cast([hi, lo, offset.to_array()]))
    }
    /// Convert an absolute affine matrix for initial scene preparation.
    /// # Errors
    /// The result must fit in the local FP32 scene.
    pub fn model(self, model: DMat4) -> Result<Mat4> {
        if model.row(3) != glam::DVec4::W {
            return Err(invalid("non-affine world matrix"));
        }
        let mut local = model.as_mat4();
        local.w_axis = (model.w_axis.truncate() - self.0).as_vec3().extend(1.);
        if !local.is_finite() {
            return Err(invalid("relative model overflow"));
        }
        Ok(local)
    }
    /// Supply the result as the projection of a `PrimaryCamera` or `CameraFrame`.
    /// # Errors
    /// Rejects nonfinite or singular relative view projections.
    pub fn view_projection(self, world_to_clip: DMat4) -> Result<Mat4> {
        let local = (world_to_clip * DMat4::from_translation(self.0)).as_mat4();
        super::visibility::matrices(local, None)?;
        Ok(local)
    }
    /// Three affine rows with the high translations, then the XYZ residual.
    /// Transpose the outer dimension into four vertically stacked planes
    /// for `QueryCache::gpu_world_transforms`. Static uploads are reusable.
    /// # Errors
    /// Rejects non-affine inputs and transforms outside FP32 storage range.
    pub fn world_rows(model: DMat4) -> Result<[[f32; 4]; 4]> {
        if model.row(3) != glam::DVec4::W || !model.as_mat4().is_finite() {
            return Err(invalid("invalid world matrix"));
        }
        let m = model.as_mat4();
        let [_, lo] = split(model.w_axis.truncate())?;
        Ok([
            m.row(0).to_array(),
            m.row(1).to_array(),
            m.row(2).to_array(),
            lo,
        ])
    }
}
