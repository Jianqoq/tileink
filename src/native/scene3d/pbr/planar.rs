//! Reflect the view about mean sea level. Reuse the opaque radiance pass
//! and depth attachment but keep a distinct colour target for off-screen hits.
use super::{Frame, Mat4, NativeError, NativeSubmission, NativeTexture, Renderer3D, Scene, Stage};
use glam::Vec3;

/// Invert the three linear rows that map an eye-relative displacement
/// to clip X, Y and W. Pixel Z has already lost the precision needed for
/// contact shadows when the far/near ratio is large.
pub(super) fn camera_rays(header: &mut super::Row, camera: Mat4) {
    let inverse = glam::Mat3::from_cols(
        camera.row(0).truncate(),
        camera.row(1).truncate(),
        camera.row(3).truncate(),
    )
    .transpose()
    .inverse();
    for (row, axis) in
        header[98..101]
            .iter_mut()
            .zip([inverse.x_axis, inverse.y_axis, inverse.z_axis])
    {
        *row = axis.extend(0.).to_array();
    }
}

impl Renderer3D {
    /// Capture solid geometry above an enabled ocean once per view. The
    /// additional colour attachment is released when the pass is inactive.
    pub fn set_planar_reflections(&mut self, enabled: bool) {
        if self.planar_reflections != enabled {
            self.planar_reflections = enabled;
            self.reset_history();
        }
    }
}

pub(super) fn camera(view: Mat4, level: f32) -> Mat4 {
    view * Mat4::from_translation(Vec3::Y * (2. * level)) * Mat4::from_scale(Vec3::new(1., -1., 1.))
}

impl Scene<'_> {
    pub(super) fn reflection(
        &self,
        frame: &mut Frame<'_>,
        mirror: Mat4,
        out: &NativeTexture,
    ) -> Result<NativeSubmission, NativeError> {
        let camera = std::mem::replace(&mut frame.camera, mirror);
        let original = frame.table[0];
        let header = &mut frame.table[0];
        header[..4].copy_from_slice(&mirror.inverse().to_cols_array_2d());
        header[8..12].copy_from_slice(&mirror.to_cols_array_2d());
        camera_rays(header, mirror);
        header[12][1] = 2. * header[95][0] - header[12][1];
        header[97][1] = 1.;
        // The main depth texture has no valid samples for the reflected view.
        header[16][0] = 0.;
        header[83][1] = 0.;
        header[92][2] = 0.;
        let work = self.pass(frame, Stage::Background, out);
        frame.table[0] = original;
        frame.camera = camera;
        work
    }
}
