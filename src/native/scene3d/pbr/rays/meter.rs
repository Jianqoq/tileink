//! GPU-only exposure. Histogram scratch is leased per submission. A view
//! carries just one scalar forward, ping-ponged to avoid a read/write alias.
use super::{NativeContext, NativeTexture, Result, invalid, output};
use crate::{
    NativeShaderBatch, NativeShaderResource, ShaderBindingKind as B, ShaderExtent, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderTextureFormat as F,
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Asymmetric adaptation speeds in stops per second. Bright and dark refer
/// to the destination scene, so entering sunlight reduces display gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeAdaptation {
    pub to_bright: f32,
    pub to_dark: f32,
    /// Switch from constant speed to smooth exponential convergence here, in EV.
    pub transition: f32,
    /// Set for fixed-rate captures. Interactive views use elapsed time by default.
    pub frame_interval: Option<Duration>,
}
impl Default for EyeAdaptation {
    fn default() -> Self {
        Self {
            to_bright: 3.,
            to_dark: 1.,
            transition: 1.5,
            frame_interval: None,
        }
    }
}

/// Live HDR metering, before the display curve and UI. Exposure limits and
/// compensation continue to come from `RayDisplay` and `RaySettings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayMetering {
    /// Fractions of weighted pixels to keep, e.g. [0.05, 0.95].
    pub percentiles: [f32; 2],
    /// Blend between a uniform screen and a centre-weighted radial mask.
    pub center_weight: f32,
    /// Desired scene-linear luminance before the display curve.
    pub target_luminance: f32,
    /// None snaps to this frame's reading.
    pub adaptation: Option<EyeAdaptation>,
}
impl Default for RayMetering {
    fn default() -> Self {
        Self {
            percentiles: [0.05, 0.95],
            center_weight: 0.5,
            target_luminance: 0.042,
            adaptation: Some(EyeAdaptation::default()),
        }
    }
}

impl RayMetering {
    pub(in crate::native::scene3d) fn validate(self) -> Result<()> {
        let [lo, hi] = self.percentiles;
        if !(lo >= 0.
            && hi <= 1.
            && hi - lo >= 1e-4
            && (0.0..=1.).contains(&self.center_weight)
            && self.target_luminance.is_normal()
            && self.target_luminance > 0.)
        {
            return Err(invalid("invalid automatic exposure histogram settings"));
        }
        if let Some(speed) = self.adaptation
            && [speed.to_dark, speed.to_bright, speed.transition]
                .iter()
                .any(|v| !v.is_normal() || *v <= 0.)
        {
            return Err(invalid("invalid eye adaptation speeds or transition"));
        }
        Ok(())
    }
}

pub(super) struct Histogram {
    pipeline: ShaderPipeline,
    state: [NativeTexture; 2],
    latest: Cell<Option<(usize, Instant)>>,
}

impl Histogram {
    pub(super) fn new(ctx: &NativeContext, size: [u32; 2]) -> Result<Self> {
        let state = || ctx.create_texture_format([1, 1], 1, false, F::Rgba32Float);
        let groups = size.map(|n| n.min(1024).div_ceil(32));
        let hdr = R::Texture(F::Rgba32Float);
        let resources = vec![
            ShaderResource::External {
                index: 0,
                kind: R::Buffer,
            },
            ShaderResource::External {
                index: 1,
                kind: hdr,
            },
            ShaderResource::External {
                index: 2,
                kind: hdr,
            },
            ShaderResource::External {
                index: 3,
                kind: hdr,
            },
            ShaderResource::Texture {
                extent: ShaderExtent::Fixed([128, groups[0] * groups[1]]),
                format: F::R32Float,
            },
            ShaderResource::Sampler(crate::ShaderSampler::Linear),
        ];
        let source = include_str!("../../../../shaders/sampling/scene/ray_histogram.hlsl");
        let passes = vec![
            output::pass(
                source.into(),
                [16, 16, 1],
                [groups[0], groups[1], 1],
                &[
                    ("source", B::Texture, 1),
                    ("bilinear", B::Sampler, 5),
                    ("tile", B::WriteTexture(F::R32Float), 4),
                    ("Meter", B::Uniform(48), 0),
                ],
            )?,
            output::pass(
                format!("#define RESOLVE_HISTOGRAM 1\n{source}"),
                [1024, 1, 1],
                [1, 1, 1],
                &[
                    ("histogram", B::Texture, 4),
                    ("previous", B::Texture, 2),
                    ("result", B::WriteTexture(F::Rgba32Float), 3),
                    ("Meter", B::Uniform(48), 0),
                ],
            )?,
        ];
        Ok(Self {
            pipeline: ShaderPipeline::new(resources, passes)
                .map_err(|e| invalid(&e.to_string()))?,
            state: [state()?, state()?],
            latest: Cell::new(None),
        })
    }

    pub(super) fn reset(&self) {
        self.latest.set(None);
    }

    pub(super) fn record(
        &self,
        b: &mut NativeShaderBatch,
        source: NativeShaderResource,
        params: RayMetering,
        exposure: [f32; 3],
        now: Option<Instant>,
    ) -> Result<NativeShaderResource> {
        let previous = self.latest.get();
        if now.is_none()
            && let Some((slot, _)) = previous
        {
            return b.import_texture(&self.state[slot]);
        }
        let dt = match (now, previous, params.adaptation) {
            (Some(t), Some((_, last)), Some(a)) => a
                .frame_interval
                .unwrap_or_else(|| t.saturating_duration_since(last))
                .as_secs_f32(),
            _ => -1.,
        };
        let speed = params.adaptation.unwrap_or_default();
        let [low, high] = params.percentiles;
        let [compensation, min, max] = exposure;
        let constants = [
            compensation,
            min,
            max,
            params.target_luminance.log2(),
            low,
            high,
            params.center_weight,
            0.,
            dt,
            speed.to_bright,
            speed.to_dark,
            speed.transition,
        ];
        // A cut uses the source as a valid unused binding. No read from a
        // fresh, uninitialized texture, no GPU clear and no CPU readback.
        let old = match previous {
            None => source,
            Some((slot, _)) => b.import_texture(&self.state[slot])?,
        };
        let next = b.overwrite_texture(&self.state[self.next()])?;
        let uniform = b.buffer(bytemuck::bytes_of(&constants).to_vec())?;
        b.record(&self.pipeline, &[uniform, source, old, next])?;
        Ok(next)
    }

    fn next(&self) -> usize {
        self.latest.get().map_or(0, |(i, _)| 1 - i)
    }

    pub(super) fn publish(&self, now: Instant) {
        self.latest.set(Some((self.next(), now)));
    }
}

#[cfg(test)]
mod tests;
