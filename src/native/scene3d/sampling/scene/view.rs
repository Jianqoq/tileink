//! An independent sampling pass. Camera, random keys, visibility and replay
//! feed the next pass on the queue without CPU readback or a path catalog.
use super::super::{
    resident::texture,
    restir::{Estimate, GpuSparse, Inputs, Settings, Strategy},
};
use super::{QueryKernel, QueryView, Result, SamplingDevice, invalid};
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
    pub allocation: Option<&'a NativeTexture>,
}

/// Sample the fraction of open geometric paths to tagged triangles.
/// There is no lighting or material weighting in this estimator.
pub struct GpuSceneSampler {
    primary: QueryKernel,
    size: [u32; 2],
    receivers: [NativeTexture; 2],
    current: usize,
    last: Option<Mat4>,
    sparse: GpuSparse,
}
impl GpuSceneSampler {
    /// Direct requires one segment, indirect two. Path uses the specified
    /// length. Enhanced samples lengths between one and the given maximum.
    /// # Errors
    /// Rejects unavailable hardware, invalid segment count, grid or settings.
    pub fn new(d: &SamplingDevice, size: [u32; 2], s: Settings, segments: u8) -> Result<Self> {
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
        let sparse = GpuSparse::new_scene(d, size, s, &callbacks)?;
        let grid = [size[0], size[1] * 4];
        Ok(Self {
            primary: QueryKernel::default(),
            size,
            receivers: [texture(d, grid)?, texture(d, grid)?],
            current: 0,
            last: None,
            sparse,
        })
    }
    /// The returned submission covers primary queries and all reuse passes
    /// on the same queue. Only diagnostic readback requires synchronization.
    /// # Errors
    /// Requires an endpoint, finite projection, valid budget and compatible device.
    pub fn run(&mut self, scene: &QueryView, f: CameraFrame<'_>) -> Result<NativeSubmission> {
        let vp = f.view_projection;
        if scene.endpoints == 0 || !vp.is_finite() || vp.determinant() == 0. {
            return Err(invalid("missing endpoints or invalid view projection"));
        }
        let inv = vp.inverse();
        if !inv.is_finite() {
            return Err(invalid("nonfinite inverse projection"));
        }
        let matrices = [
            inv.transpose().to_cols_array_2d(),
            self.last.unwrap_or(vp).transpose().to_cols_array_2d(),
        ];
        let next = 1 - self.current;
        let receivers = &self.receivers[next];
        let job = self.sparse.run_camera(
            Inputs {
                number: f.number,
                generation: f.generation,
                receivers,
                proposals: scene,
                draws: f.draws,
                candidates: f.candidates,
                allocation: f.allocation,
            },
            self.primary.get(scene, self.size, true)?,
            bytemuck::bytes_of(&matrices),
        )?;
        self.current = next;
        self.last = Some(vp);
        Ok(job)
    }
    /// Normal/depth, instance/primitive/barycentrics, motion and world position/validity.
    #[must_use]
    pub fn receivers(&self) -> Option<&NativeTexture> {
        self.last.map(|_| &self.receivers[self.current])
    }
    /// The four-plane GPU reservoir. The second plane holds visibility and age.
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
