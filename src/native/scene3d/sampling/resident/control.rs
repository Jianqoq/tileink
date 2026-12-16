use super::super::Adaptive;
use super::{
    NativeSubmission, NativeTexture, Result, SamplingDevice, ShaderPipeline, build, invalid,
    params, step, texture,
};

/// The host forwards one completed time measurement. Filtering, fractional
/// budget state and the target consumed by the allocator remain on device.
pub struct GpuController {
    device: SamplingDevice,
    kernel: ShaderPipeline,
    target: f32,
    history: [NativeTexture; 2],
    live: Option<usize>,
}
impl GpuController {
    /// # Errors
    /// Invalid millisecond target, compilation or allocation failure.
    pub fn new(d: &SamplingDevice, target_ms: f32) -> Result<Self> {
        if !target_ms.is_normal() || target_ms <= 0. {
            return Err(invalid("invalid time target"));
        }
        let kernel = build(
            [1, 1],
            &["prior"],
            "",
            "",
            include_str!("../../../../shaders/sampling/control.hlsli"),
        )?;
        Ok(Self {
            device: d.clone(),
            kernel,
            target: target_ms,
            history: [d.upload([1, 1], &[[0.; 4]])?, texture(d, [1, 1])?],
            live: None,
        })
    }
    pub const fn reset(&mut self) {
        self.live = None;
    }
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.live.map(|i| &self.history[i])
    }
    /// # Errors
    /// Invalid budget or device failure. Missing timestamps preserve state.
    pub fn observe(&mut self, b: Adaptive, completed_ms: Option<f32>) -> Result<NativeSubmission> {
        b.validate().map_err(|e| invalid(&e.to_string()))?;
        let mut c = params([1, 1]);
        c[1] = [b.min, b.max, b.target, u32::from(self.live.is_some())];
        let ms = completed_ms
            .filter(|v| *v > 0. && v.is_normal())
            .unwrap_or(0.);
        c[2] = [ms.to_bits(), self.target.to_bits(), 0, 0];
        let src = self.live.unwrap_or(0);
        let job = step(
            &self.device,
            &self.kernel,
            &c,
            &[&self.history[src]],
            &self.history[1 - src],
        )?;
        self.live = Some(1 - src);
        Ok(job)
    }
}
