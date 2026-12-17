//! An independent sampling pass. Camera, random keys, visibility and replay
//! feed the next pass on the queue without CPU readback or a path catalog.
use super::super::restir::{Estimate, GpuSparse, Inputs, Settings, Strategy};
use super::{GpuVisibility, PrimaryCamera, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeSubmission, NativeTexture};
use glam::Mat4;

/// Per-frame constants. An optional allocation texture supplies GPU draw counts.
#[derive(Clone, Copy)]
pub struct CameraFrame<'a> {
    /// Finite near and far planes, clip depth 0 at near and 1 at far.
    pub view_projection: Mat4,
    pub number: u32,
    /// Change this on a camera cut.
    pub generation: u32,
    pub draws: u32,
    pub candidates: u32,
    /// Per-pixel counts or one count per 2×2 quad (rounded up).
    pub allocation: Option<&'a NativeTexture>,
}

/// Sample the fraction of open geometric paths to tagged triangles.
/// There is no lighting or material weighting in this estimator.
pub struct GpuSceneSampler {
    visibility: GpuVisibility,
    prewarm: Option<super::TransformStream>,
    detail: Option<super::detail::Budget>,
    sparse: GpuSparse,
    feedback: Option<super::feedback::Budget>,
}
impl GpuSceneSampler {
    /// Direct requires one segment, indirect two. Path uses the specified
    /// length. Enhanced samples lengths between one and the given maximum.
    /// # Errors
    /// Rejects unavailable hardware, invalid segment count, grid or settings.
    pub fn new(d: &SamplingDevice, size: [u32; 2], s: Settings, segments: u8) -> Result<Self> {
        Self::with_visibility(GpuVisibility::new(d, size)?, s, segments)
    }
    /// Share one primary ray, transform history and material evaluation across
    /// visibility, diagnostics and sampling, even with a nonuniform draw budget.
    /// # Errors
    /// Rejects invalid segment counts or reservoir settings.
    pub fn with_visibility(
        mut visibility: GpuVisibility,
        s: Settings,
        segments: u8,
    ) -> Result<Self> {
        visibility.enable_motion();
        let (d, size) = visibility.extent();
        if segments == 0
            || matches!(s.strategy, Strategy::Direct) && segments != 1
            || matches!(s.strategy, Strategy::Indirect) && segments != 2
        {
            return Err(invalid("invalid segment count for sampling strategy"));
        }
        let callbacks = format!(
            "#define TI_SEGMENTS {segments}u\n{}",
            include_str!("../../../../shaders/sampling/scene/transport.hlsli")
        );
        let sparse = GpuSparse::scene(d, size, s, &callbacks, segments)?;
        Ok(Self {
            visibility,
            prewarm: None,
            detail: None,
            feedback: None,
            sparse,
        })
    }
    /// Compile the selected animation pipeline with the next successful
    /// submission, before its GPU work starts. This does not animate the
    /// scene or change the selected acceleration structure.
    pub const fn prewarm_transforms(&mut self, stream: super::TransformStream) {
        self.prewarm = Some(stream);
    }
    /// The returned submission covers primary queries and all reuse passes
    /// on the same queue. Only diagnostic readback requires synchronization.
    /// # Errors
    /// Requires an endpoint, finite projection, valid budget and compatible device.
    pub fn run(&mut self, scene: &QueryView, f: CameraFrame<'_>) -> Result<NativeSubmission> {
        if scene.endpoints == 0 {
            return Err(invalid("missing scene endpoints"));
        }
        if self
            .detail
            .as_ref()
            .is_some_and(|b| b.min > f.draws || f.allocation.is_some())
        {
            return Err(invalid("detail allocation conflicts with frame budget"));
        }
        let camera = PrimaryCamera {
            view_projection: f.view_projection,
            generation: f.generation.into(),
            ..Default::default()
        };
        // Keep the prior receiver image alive while recording this update.
        let previous = self
            .feedback
            .as_ref()
            .and_then(|g| g.output())
            .map(|_| self.visibility.hits().clone());
        let (mut frame, receivers, rotate) = self.visibility.record(scene, camera)?;
        if let Some(stream) = self.prewarm {
            stream.prewarm(&mut frame.batch, scene.endpoints != 0)?;
        }
        let allocation = if let Some(g) = &self.feedback {
            if f.allocation.is_some() {
                return Err(invalid("cannot combine allocation sources"));
            }
            g.record(
                &mut frame,
                scene,
                f,
                previous.as_ref(),
                self.sparse.texture(),
            )?
        } else {
            match &self.detail {
                Some(budget) => Some(budget.record(&mut frame.batch, &self.visibility, f.draws)?),
                None => f.allocation,
            }
        };
        let job = self.sparse.run_camera(
            Inputs {
                number: f.number,
                generation: f.generation,
                receivers: &receivers,
                proposals: scene,
                draws: f.draws,
                candidates: f.candidates,
                allocation,
            },
            frame,
        )?;
        if let Some(g) = &mut self.feedback {
            g.publish(scene, f);
        }
        self.prewarm = None;
        self.visibility.publish(scene, camera, rotate);
        Ok(job)
    }
    /// Use previous GPU timestamps and reprojected visibility statistics to
    /// choose draws between a floor and the frame maximum. None disables it.
    /// The target covers the sampler submission, including primary visibility.
    /// # Errors
    /// Incompatible allocation mode, unsupported queue or invalid target.
    pub fn adaptive_budget(&mut self, setting: Option<(u32, f32)>) -> Result<()> {
        self.adaptive_budget_at(setting, super::FeedbackRate::Pixel)
    }
    /// Configure feedback storage independently of the full-resolution estimator.
    /// Changing rate resets budget history, including on odd-sized grids.
    /// # Errors
    /// Same restrictions as [`Self::adaptive_budget`].
    pub fn adaptive_budget_at(
        &mut self,
        setting: Option<(u32, f32)>,
        rate: super::FeedbackRate,
    ) -> Result<()> {
        if setting.is_some() && self.detail.is_some() {
            return Err(invalid(
                "disable material allocation before timing feedback",
            ));
        }
        // Hosts often apply the viewport settings on every tick. Retain
        // the previous timestamps and moments when nothing has changed.
        if setting
            .zip(self.feedback.as_ref())
            .is_some_and(|(limits, prior)| prior.matches(limits, rate))
        {
            return Ok(());
        }
        self.feedback = setting
            .map(|(min, ms)| {
                super::feedback::Budget::new(
                    &self.visibility,
                    min,
                    ms,
                    rate,
                    self.sparse.rotates_reservoirs(),
                )
            })
            .transpose()?;
        Ok(())
    }
    /// Last submitted allocation, mean, variance and filtered cost scale.
    /// Quad mode returns ceil(width/2) × ceil(height/2) texels.
    #[must_use]
    pub fn allocation(&self) -> Option<&NativeTexture> {
        self.feedback.as_ref()?.output()
    }

    /// Access the same primary outputs consumed by the sampler.
    #[must_use]
    pub const fn visibility(&self) -> &GpuVisibility {
        &self.visibility
    }
    /// Optional heuristic for allocating draws between a floor and the frame
    /// maximum. The geometric visibility estimator and its PDF are unchanged.
    /// Pass None to resume constant or externally supplied allocations.
    /// # Errors
    /// Requires evaluated materials and a nonzero floor.
    pub fn detail_budget(&mut self, min: Option<u32>) -> Result<()> {
        if min.is_some() && self.feedback.is_some() {
            return Err(invalid(
                "disable timing feedback before material allocation",
            ));
        }
        self.detail = min
            .map(|m| super::detail::Budget::new(&self.visibility, m))
            .transpose()?;
        Ok(())
    }
    /// Normal/depth, instance/primitive/barycentrics, motion and world position/validity.
    #[must_use]
    pub fn receivers(&self) -> Option<&NativeTexture> {
        self.texture().map(|_| self.visibility.hits())
    }
    /// Three stacked planes for all lengths. The second holds visibility
    /// and age. The third stores the replay signature and terminal face.
    #[must_use]
    pub fn texture(&self) -> Option<&NativeTexture> {
        self.sparse.texture()
    }
    /// Optional diagnostic readback. Never invoked by the sampling passes.
    /// # Errors
    /// No submitted result, device loss or transfer failure.
    pub fn read(&self) -> Result<Vec<Estimate>> {
        self.sparse.read()
    }
}
