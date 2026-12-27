//! One RTXPT reconstruction stream per viewport. Keep the raw combined image.
use super::{GpuTransport, GpuVisibility, Result, invalid};
use crate::native::runtime::reconstruction::{
    self as sdk,
    ray_sdk::{Camera, Frame},
};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use glam::Mat4;
use std::rc::{Rc, Weak};

mod rtxpt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum RayModel {
    #[default]
    Default = 0,
    D = 4,
    E = 5,
    F = 6,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RayFilter {
    /// RTXPT-style guidance and a single RR evaluation. No hit-distance
    /// textures, separate lighting resolve or Tileink residual correction.
    Rtxpt(RayModel),
}
/// Unjittered camera matrices. Jitter is in pixel units, positive down/right,
/// expressed as a sample offset (opposite to projected image displacement).
#[derive(Clone, Copy)]
pub struct FilterCamera {
    pub view: Mat4,
    pub projection: Mat4,
    pub jitter: [f32; 2],
    pub generation: u64,
}

/// Visibility stores previous minus current *projected* pixels. A positive
/// sample offset shifts projected geometry the opposite way. Cancel that
/// displacement once before RR applies its own jitter history.
pub(in crate::native::scene3d) fn jitter_correction(
    current: [f32; 2],
    previous: [f32; 2],
) -> [f32; 2] {
    [previous[0] - current[0], previous[1] - current[1]]
}

#[test]
fn stationary_surface_has_zero_sdk_motion_across_camera_jitter() {
    let current = [0.25, -0.375];
    let previous = [-0.125, 0.25];
    let delta = jitter_correction(current, previous);
    for i in 0..2 {
        assert_eq!(current[i] - previous[i] + delta[i], 0.);
    }
}
struct History {
    stream: Weak<()>,
    serial: u64,
    generation: u64,
    frame: Frame,
}
pub struct GpuRayFilter {
    kernel: FilterPass,
    out: NativeTexture,
}
#[derive(Clone, Copy)]
enum FilterStage {
    Prepare,
    Compose,
    Upscale,
}

pub(in crate::native::scene3d) struct FilterPass {
    session: Rc<sdk::Session>,
    prepare: ShaderPipeline,
    compose: ShaderPipeline,
    planes: Vec<NativeTexture>,
    pending: Option<History>,
    history: Option<History>,
}
impl GpuRayFilter {
    /// # Errors
    /// Rejects missing SDKs or unsupported hardware without falling back silently.
    pub fn new(primary: &GpuVisibility, method: RayFilter) -> Result<Self> {
        let (device, size) = primary.extent();
        Ok(Self {
            kernel: FilterPass::new(&device.context, size, method)?,
            out: super::super::resident::texture(device, size)?,
        })
    }
    pub fn reset(&mut self) {
        self.kernel.reset();
    }
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.kernel.history.as_ref().map(|_| &self.out)
    }
    /// # Errors
    /// Requires RTXPT guides and visibility from the same submission chain.
    pub fn run(
        &mut self,
        primary: &GpuVisibility,
        transport: &GpuTransport,
        camera: FilterCamera,
    ) -> Result<NativeSubmission> {
        let mut batch = NativeShaderBatch::new(&self.out.context);
        let color = transport
            .output()
            .ok_or_else(|| invalid("missing transport output"))?;
        let output = batch.overwrite_texture(&self.out)?;
        self.kernel.record(
            &mut batch,
            RayFrame {
                color,
                primary,
                transport,
                camera,
                output,
            },
        )?;
        let job = batch.submit()?;
        self.kernel.accepted();
        Ok(job)
    }
}
use crate::scene3d::pbr::plugins::{RayFrame, RayPass};
impl FilterPass {
    fn previous(&self, primary: &GpuVisibility, generation: u64) -> Option<&History> {
        self.history.as_ref().filter(|h| {
            h.stream.ptr_eq(&Rc::downgrade(&primary.stream))
                && h.serial.wrapping_add(1) == primary.serial
                && h.generation == generation
        })
    }
    pub(in crate::native::scene3d) fn new(
        ctx: &crate::NativeContext,
        size: [u32; 2],
        method: RayFilter,
    ) -> Result<Self> {
        Self::with_resolution(
            ctx,
            crate::native::scene3d::resolution::Plan::native(size),
            method,
        )
    }

    pub(in crate::native::scene3d) fn with_resolution(
        ctx: &crate::NativeContext,
        film: crate::native::scene3d::resolution::Plan,
        method: RayFilter,
    ) -> Result<Self> {
        let RayFilter::Rtxpt(model) = method;
        let session =
            sdk::Session::filter(ctx, film.input, film.output, film.mode.ngx(), model as u32)
                .ok_or_else(|| invalid("DLSS Ray Reconstruction unavailable"))?;
        let planes = sdk::RTXPT_FORMATS
            .into_iter()
            .enumerate()
            .map(|(i, format)| ctx.create_texture_format(session.image_extent(i), 1, false, format))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            session,
            prepare: rtxpt::pipeline(film.input, FilterStage::Prepare)?,
            compose: rtxpt::pipeline(
                film.output,
                if film.input == film.output {
                    FilterStage::Compose
                } else {
                    FilterStage::Upscale
                },
            )?,
            planes,
            history: None,
            pending: None,
        })
    }
}
impl RayPass for FilterPass {
    fn diagnostic_input(&self, view: crate::scene3d::pbr::RayView) -> Option<&NativeTexture> {
        self.planes.get(view.rr_plane()?)
    }
    fn scratch_bytes_per_pixel(&self) -> u32 {
        sdk::RTXPT_FORMATS
            .iter()
            .map(|f| f.bytes_per_pixel() as u32)
            .sum()
    }
    fn reset(&mut self) {
        self.history = None;
        self.pending = None;
    }
    // RR can follow lighting animation. A cut or a different visibility
    // stream still rejects the previous frame in previous().
    fn emission_changed(&mut self) {}
    fn history_index(&self) -> Option<u32> {
        self.history.as_ref().map(|h| h.frame.index)
    }
    fn accepted(&mut self) {
        self.history = self.pending.take();
    }
    fn record(&mut self, b: &mut NativeShaderBatch, input: RayFrame<'_>) -> Result<()> {
        let RayFrame {
            primary, camera, ..
        } = input;
        let (_, size) = primary.extent();
        if size != self.session.size
            || [camera.view, camera.projection]
                .iter()
                .any(|m| !m.is_finite() || m.determinant() == 0.)
            || !camera.jitter.iter().all(|v| v.is_finite() && v.abs() <= 1.)
        {
            return Err(invalid("invalid ray filter camera or extent"));
        }
        let mut projection = camera.projection;
        if primary.camera_flags()?[0] == 0 {
            let mut rows = projection.transpose();
            rows.z_axis = rows.w_axis - rows.z_axis;
            projection = rows.transpose();
        }
        let current = Camera {
            view: camera.view.to_cols_array(),
            projection: projection.to_cols_array(),
            jitter: camera.jitter,
        };
        let stream = Rc::downgrade(&primary.stream);
        let history = self.previous(primary, camera.generation);
        let previous = history.map_or(current, |h| h.frame.current);
        let frame = Frame {
            current,
            previous,
            index: history.map_or(0, |h| h.frame.index.wrapping_add(1)),
        };

        rtxpt::record(self, b, &input, frame)?;
        self.history = None;
        self.pending = Some(History {
            stream,
            serial: primary.serial,
            generation: camera.generation,
            frame,
        });
        Ok(())
    }
}
