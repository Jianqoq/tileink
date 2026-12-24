//! Hardware coverage and view-local jitter for external HDR reconstruction.
use super::{Mat4, NativeContext, NativeError, Renderer3D, Vec3, invalid};
mod motion;
pub(super) use motion::Motion;
/// Hardware raster coverage. Use the same count for color and depth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Msaa {
    #[default]
    Off = 1,
    X2 = 2,
    X4 = 4,
    X8 = 8,
}
impl Msaa {
    #[must_use]
    pub const fn samples(self) -> u32 {
        self as u32
    }
}
impl NativeContext {
    /// Query the intersection of RGBA8, HDR and depth attachment support.
    /// A transparent draw can switch a viewport to HDR at any time.
    #[must_use]
    pub fn supports_msaa(&self, mode: Msaa) -> bool {
        mode == Msaa::Off || self.adapter.supports_samples(mode.samples())
    }
}

impl Renderer3D {
    /// Reset temporal sampling after cuts or discontinuous changes to assets and
    /// camera projection. Ordinary motion is reprojected from world positions.
    pub fn reset_history(&mut self) {
        if let Some(view) = &mut self.rays {
            view.reset();
        }
        self.resolution.index = 0;
        if let Some(t) = &mut self.pbr {
            t.reset_motion();
        }
    }
}

/// A longer low-discrepancy cycle at reduced input sizes gives each output
/// pixel the same number of observations. The offset passed to the SDK is
/// in input pixels, with the opposite sign to the projected geometry.
pub(super) fn jittered(
    camera: Mat4,
    size: [u32; 2],
    output: [u32; 2],
    index: u32,
) -> (Mat4, [f32; 2]) {
    let phases = (8. * (output[0] as f32 / size[0] as f32).powi(2)).round() as u32;
    halton_jitter(camera, size, index % phases.max(1) + 1)
}

fn halton_jitter(camera: Mat4, size: [u32; 2], n: u32) -> (Mat4, [f32; 2]) {
    fn halton(mut n: u32, base: u32) -> f32 {
        let mut value = 0.;
        let mut weight = 1.;
        while n > 0 {
            weight /= base as f32;
            value += (n % base) as f32 * weight;
            n /= base;
        }
        value - 0.5
    }
    let offset = [halton(n, 2), halton(n, 3)];
    (shifted(camera, size, offset), offset)
}

pub(super) fn shifted(camera: Mat4, size: [u32; 2], [x, y]: [f32; 2]) -> Mat4 {
    Mat4::from_translation(Vec3::new(
        2. * x / size[0] as f32,
        -2. * y / size[1] as f32,
        0.,
    )) * camera
}

#[test]
fn jitter_tracks_internal_pixels_and_wraps_at_display_density() {
    let sample = |i| jittered(Mat4::IDENTITY, [320, 180], [640, 360], i);
    assert_eq!(sample(0), sample(32));
    assert_ne!(sample(0), sample(8));
    for i in 0..32 {
        let (m, [x, y]) = sample(i);
        assert!(x.abs() <= 0.5 && y.abs() <= 0.5);
        assert!((m.w_axis.x * 160. - x).abs() < 1e-6);
        assert!((m.w_axis.y * 90. + y).abs() < 1e-6);
    }
}
