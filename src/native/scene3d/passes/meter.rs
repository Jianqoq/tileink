//! GPU-only exposure. Histogram scratch is leased per submission. A view
//! carries just one scalar forward, ping-ponged to avoid a read/write alias.
use super::{Result, dispatch, display as output, invalid};
use crate::{
    NativeContext, NativeError, NativeShaderBatch, NativeShaderResource, NativeTexture,
    ShaderBindingKind as B, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderTextureFormat as F,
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
    measure: ShaderPipeline,
    resolve: ShaderPipeline,
    tiles: [u32; 2],
    state: [NativeTexture; 2],
    latest: Cell<Option<(usize, Instant)>>,
}

impl Histogram {
    pub(super) fn new(ctx: &NativeContext, size: [u32; 2]) -> Result<Self> {
        let state = || ctx.create_texture_format([1, 1], 1, false, F::Rgba32Float);
        let groups = size.map(|n| n.min(1024).div_ceil(32));
        let hdr = R::Texture(F::Rgba32Float);
        let tiles = R::Texture(F::R32Float);
        let source = include_str!("../../../shaders/sampling/scene/ray_histogram.hlsl");
        let build = |kinds: [R; 4], pass| {
            let resources = kinds
                .into_iter()
                .enumerate()
                .map(|(index, kind)| ShaderResource::External { index, kind })
                .collect();
            ShaderPipeline::new(resources, vec![pass]).map_err(|e| invalid(&e.to_string()))
        };
        let measure = build(
            [hdr, R::Sampler, tiles, R::Buffer],
            output::pass(
                source.into(),
                [16, 16, 1],
                [groups[0], groups[1], 1],
                &[
                    ("source", B::Texture, 0),
                    ("bilinear", B::Sampler, 1),
                    ("tile", B::WriteTexture(F::R32Float), 2),
                    ("Meter", B::Uniform(48), 3),
                ],
            )?,
        )?;
        let resolve = build(
            [tiles, hdr, hdr, R::Buffer],
            output::pass(
                format!("#define RESOLVE_HISTOGRAM 1\n{source}"),
                [1024, 1, 1],
                [1, 1, 1],
                &[
                    ("histogram", B::Texture, 0),
                    ("previous", B::Texture, 1),
                    ("result", B::WriteTexture(F::Rgba32Float), 2),
                    ("Meter", B::Uniform(48), 3),
                ],
            )?,
        )?;
        Ok(Self {
            measure,
            resolve,
            tiles: [128, groups[0] * groups[1]],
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
        let tiles = self.measure(b, source, uniform)?;
        self.resolve(b, tiles, old, next, uniform)?;
        Ok(next)
    }

    fn measure(
        &self,
        batch: &mut NativeShaderBatch,
        source: NativeShaderResource,
        uniform: NativeShaderResource,
    ) -> Result<NativeShaderResource> {
        let tiles = batch
            .batch
            .shader_texture(self.tiles, F::R32Float)
            .map(NativeShaderResource)
            .map_err(NativeError::Recording)?;
        let linear = batch.sampler(crate::ShaderSampler::Linear);
        dispatch(batch, &self.measure, &[source, linear, tiles, uniform])?;
        Ok(tiles)
    }

    fn resolve(
        &self,
        batch: &mut NativeShaderBatch,
        tiles: NativeShaderResource,
        previous: NativeShaderResource,
        output: NativeShaderResource,
        uniform: NativeShaderResource,
    ) -> Result<()> {
        dispatch(batch, &self.resolve, &[tiles, previous, output, uniform])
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
