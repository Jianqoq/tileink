//! Explicit, single-frame reference films. A film borrows the resident scene at
//! submission time and owns only its cropped estimator, moments and comparison.
//! No optional resources or work are attached to the live viewport.
mod inspect;
use super::{
    NativeTexture, RayDisplay, ReferenceWindow, Renderer3D, Result, SamplingDevice, View, Viewport,
    invalid, output,
};
use crate::{
    NativeShaderBatch, NativeSubmission, ShaderBindingKind as B, ShaderPipeline, ShaderResource,
    ShaderResourceKind as R, ShaderTextureFormat as F,
};
pub use inspect::{ReconstructionPixel, ReferenceEvent, ReferencePixel, ReferenceReplay};

/// How to display the reference inside its half-open pixel rectangle.
/// Pixels outside the rectangle always show the frozen live beauty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReferencePreview {
    /// Live on the left, reference on the right. Fraction of the region width.
    Split(f32),
    /// Replace the whole region.
    Reference,
    /// Mean absolute difference of display RGB in [0, 1], after the same
    /// exposure, tone mapping and sRGB transfer. Red at or above this value.
    Error(f32),
    /// Relative standard error of scene-linear luminance. Red at the given fraction.
    Noise(f32),
    /// Stability score based on precision vs. the requested relative noise,
    /// with a low-sample penalty. This is not a probability of correctness.
    Confidence(f32),
}

impl ReferencePreview {
    fn params(self, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> Result<[u32; 8]> {
        let (mode, divider, ceiling) = match self {
            Self::Split(at) if (0.0..=1.0).contains(&at) => {
                (0, (at * w as f32).round() as u32, 1.0)
            }
            Self::Reference => (1, 0, 1.0),
            Self::Error(scale) if scale > 0. && scale <= 1. => (2, 0, scale),
            Self::Noise(scale) if scale > 0. && scale <= 1. => (3, 0, scale),
            Self::Confidence(goal) if goal > 0. && goal <= 1. => (4, 0, goal),
            _ => return Err(invalid("invalid comparison scale or split")),
        };
        Ok([x, y, w, h, mode, divider, ceiling.to_bits(), 0])
    }
}

/// GPU-resident progressive, independent path tracing for a single live frame.
/// Dropping the object releases the film. Recording another live frame
/// invalidates it, even if the camera has not moved.
pub struct ProgressiveReference {
    window: ReferenceWindow,
    origin: [u32; 2],
    size: [u32; 2],
    samples: u32,
    films: [NativeTexture; 2],
    accumulate: ShaderPipeline,
    reduction: Option<(ShaderPipeline, NativeTexture)>,
    display: RayDisplay,
    histogram: bool,
    preview: ShaderPipeline,
    target: NativeTexture,
}

impl Renderer3D {
    /// Start a separate reference film on the last submitted scene. Pass the
    /// same unjittered view as the live draw. Origin is top left in film pixels.
    /// The region affects path count and storage, never framing or ray cones.
    /// # Errors
    /// Requires a live frame, a valid camera and a nonempty region inside it.
    pub fn begin_ray_reference(
        &self,
        view: View,
        origin: [u32; 2],
        size: [u32; 2],
    ) -> Result<ProgressiveReference> {
        let v = live(self)?;
        let window = ReferenceWindow::new(
            self.ray_scene().ok_or_else(|| invalid("missing scene"))?,
            &v.hits,
            view.matrices(v.size)?,
            v.size,
            origin,
            size,
        )?;
        let ctx = &self.context;
        let film = || ctx.create_texture_format(size, 1, false, F::Rgba32Float);
        Ok(ProgressiveReference {
            window,
            origin,
            size,
            samples: 0,
            films: [film()?, film()?],
            accumulate: pipeline(size, false)?,
            reduction: None,
            display: self.ray_display,
            histogram: v.display.histogram(),
            preview: output::pipeline(v.size, self.ray_display, true, v.display.histogram())?,
            target: ctx.create_texture(v.size[0], v.size[1])?,
        })
    }
}

fn live(renderer: &Renderer3D) -> Result<&Viewport> {
    renderer
        .rays
        .as_deref()
        .filter(|v| v.ready)
        .ok_or_else(|| invalid("reference needs a submitted ray frame"))
}

impl ProgressiveReference {
    /// Number of complete, independent paths per pixel.
    #[must_use]
    pub const fn samples(&self) -> u32 {
        self.samples
    }

    /// Discard all moments. The first draw overwrites the entire region.
    pub const fn restart(&mut self) {
        self.samples = 0;
    }

    /// Trace one independent sample per selected pixel. Wait for it before
    /// advancing the count so callers can interrupt between any two samples.
    /// # Errors
    /// Stale live frame, exhausted FP32 sample counter, or device failure.
    pub fn advance(&mut self, renderer: &Renderer3D) -> Result<()> {
        self.advance_batch(renderer, 1).map(|_| ())
    }

    /// Submit up to eight samples per pixel before the next presentation.
    /// Film updates retain their original order. Returns the number completed,
    /// limited by the precision of the FP32 sample count.
    /// # Errors
    /// Invalid batch size, stale film or failed submission. A failed batch
    /// discards its accumulation because both ping-pong targets may be dirty.
    pub fn advance_batch(&mut self, renderer: &Renderer3D, steps: u32) -> Result<u32> {
        if !(1..=8).contains(&steps) {
            return Err(invalid("reference batch must be 1..=8 steps"));
        }
        let v = live(renderer)?;
        self.window.validate(&v.hits)?;
        if self.samples >= 1 << 24 {
            return Err(invalid("reference sample limit reached"));
        }
        let steps = steps.min((1 << 24) - self.samples);
        let result = self.run_batch(renderer, v, steps);
        if result.is_err() {
            self.restart();
        }
        result
    }

    fn run_batch(&mut self, renderer: &Renderer3D, v: &Viewport, steps: u32) -> Result<u32> {
        // Submissions share a single ordered queue. Keep every receipt
        // alive until the corresponding trace and film update complete.
        let mut pending = Vec::with_capacity(steps as usize);
        for i in 0..steps {
            pending.push(self.submit_step(renderer, v, self.samples + i)?);
        }
        for (trace, blend) in pending {
            trace.wait()?;
            blend.wait()?;
        }
        self.samples += steps;
        Ok(steps)
    }

    fn submit_step(
        &mut self,
        renderer: &Renderer3D,
        v: &Viewport,
        index: u32,
    ) -> Result<(NativeSubmission, NativeSubmission)> {
        let (trace, path) = self.window.sample(
            renderer
                .ray_scene()
                .ok_or_else(|| invalid("missing scene"))?,
            &v.hits,
            &v.lights,
            v.settings.bounces,
            index,
        )?;
        let mut b = NativeShaderBatch::new(&renderer.context);
        let last = (index & 1) as usize;
        // No read of uninitialized VRAM for the first path.
        let previous = if index == 0 { path } else { &self.films[last] };
        let args = [
            b.buffer(bytemuck::bytes_of(&[index + 1, 0, 0, 0]).to_vec())?,
            b.import_texture(previous)?,
            b.import_texture(path)?,
            b.overwrite_texture(&self.films[1 - last])?,
        ];
        b.record(&self.accumulate, &args)?;
        Ok((trace, b.submit()?))
    }

    fn mean(&self) -> Result<&NativeTexture> {
        if self.samples == 0 {
            return Err(invalid("empty reference film"));
        }
        Ok(&self.films[(self.samples & 1) as usize])
    }

    /// Draw without sampling, advancing RR or modifying the live output.
    /// Both sides use the live frame's exposure (including automatic metering).
    /// # Errors
    /// Stale or empty film, invalid preview parameters, or GPU failure.
    pub fn present(
        &mut self,
        renderer: &Renderer3D,
        preview: ReferencePreview,
    ) -> Result<&NativeTexture> {
        let v = live(renderer)?;
        self.window.validate(&v.hits)?;
        if self.display != renderer.ray_display || self.histogram != v.display.histogram() {
            self.preview =
                output::pipeline(v.size, renderer.ray_display, true, v.display.histogram())?;
            self.histogram = v.display.histogram();
            self.display = renderer.ray_display;
        }
        let raw = renderer
            .ray_output()
            .ok_or_else(|| invalid("missing live beauty"))?;
        let mut params = preview.params(self.origin, self.size)?;
        params[7] = self.samples;
        let mut b = NativeShaderBatch::new(&renderer.context);
        let source = b.import_texture(raw)?;
        let args = [
            v.display
                .input(&mut b, raw, source, v.settings.exposure, None)?,
            source,
            b.overwrite_texture(&self.target)?,
            b.import_texture(self.mean()?)?,
            b.buffer(bytemuck::bytes_of(&params).to_vec())?,
        ];
        b.record(&self.preview, &args)?;
        b.submit()?.wait()?;
        Ok(&self.target)
    }

    /// Read the scene-linear region. Alpha is 1 for valid pixels and 0 if
    /// any path was invalid. No tone mapping or comparison graphics.
    /// # Errors
    /// Empty film or failed readback.
    pub fn read_linear(&self) -> Result<Vec<[f32; 4]>> {
        let mut pixels = SamplingDevice::new(&self.target.context).read_f32(self.mean()?)?;
        for p in &mut pixels {
            p[3] = if p[3] >= 0. { 1. } else { 0. };
        }
        Ok(pixels)
    }

    /// Estimate RMS standard error relative to RMS mean luminance, in linear
    /// light, over the selected pixels. Only block sums cross the bus.
    /// This is a convergence estimate, not a bound on image bias.
    /// # Errors
    /// Fewer than two samples, invalid paths, or device error.
    pub fn relative_error(&mut self) -> Result<f64> {
        if self.samples < 2 {
            return Err(invalid("reference needs at least two samples"));
        }
        let ctx = &self.target.context;
        if self.reduction.is_none() {
            let tiles = self.size.map(|n| n.div_ceil(16));
            self.reduction = Some((
                pipeline(self.size, true)?,
                ctx.create_texture_format(tiles, 1, false, F::Rgba32Float)?,
            ));
        }
        let (reduce, tiles) = self
            .reduction
            .as_ref()
            .ok_or_else(|| invalid("missing reference reduction"))?;
        let mut b = NativeShaderBatch::new(ctx);
        let args = [b.import_texture(self.mean()?)?, b.overwrite_texture(tiles)?];
        b.record(reduce, &args)?;
        b.submit()?.wait()?;
        estimate(&SamplingDevice::new(ctx).read_f32(tiles)?, self.samples)
    }
}

fn estimate(tiles: &[[f32; 4]], samples: u32) -> Result<f64> {
    let mut sum = 0.;
    let mut power = 0.;
    for &[m2, y2, invalid_count, _] in tiles {
        if invalid_count != 0. || !m2.is_finite() || !y2.is_finite() {
            return Err(invalid("invalid paths in reference film"));
        }
        sum += f64::from(m2);
        power += f64::from(y2);
    }
    let n = f64::from(samples);
    Ok(if sum == 0. {
        0.
    } else {
        (sum / (n * (n - 1.) * power)).sqrt()
    })
}

fn pipeline([w, h]: [u32; 2], reduce: bool) -> Result<ShaderPipeline> {
    let shader = include_str!("../../../../shaders/sampling/scene/reference_mean.hlsl");
    let mut kinds = Vec::new();
    let (source, side, bindings) = if reduce {
        (
            format!("#define REDUCE_ERROR 1\n{shader}"),
            16u32,
            vec![
                ("film", B::Texture, 0),
                ("blocks", B::WriteTexture(F::Rgba32Float), 1),
            ],
        )
    } else {
        kinds.push(R::Buffer);
        (
            shader.into(),
            8,
            vec![
                ("Count", B::Uniform(16), 0),
                ("previousFilm", B::Texture, 1),
                ("path", B::Texture, 2),
                ("updated", B::WriteTexture(F::Rgba32Float), 3),
            ],
        )
    };
    kinds.resize(bindings.len(), R::Texture(F::Rgba32Float));
    let pass = output::pass(
        source,
        [side, side, 1],
        [w.div_ceil(side), h.div_ceil(side), 1],
        &bindings,
    )?;
    let resources = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    ShaderPipeline::new(resources, vec![pass]).map_err(|e| invalid(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_preview_is_local_and_endpoints_are_exact() {
        let rect = |v: ReferencePreview| v.params([71, 9], [37, 5]);
        assert_eq!(rect(ReferencePreview::Split(0.)).unwrap()[5], 0);
        assert_eq!(rect(ReferencePreview::Split(0.5)).unwrap()[5], 19);
        assert_eq!(rect(ReferencePreview::Split(1.)).unwrap()[5], 37);
        assert!(rect(ReferencePreview::Split(f32::NAN)).is_err());
        assert!(rect(ReferencePreview::Error(0.)).is_err());
        assert!(rect(ReferencePreview::Error(f32::INFINITY)).is_err());
        assert!(rect(ReferencePreview::Noise(1.1)).is_err());
        assert!(rect(ReferencePreview::Confidence(f32::NAN)).is_err());
        assert_eq!(rect(ReferencePreview::Noise(0.1)).unwrap()[4], 3);
        assert_eq!(rect(ReferencePreview::Confidence(0.05)).unwrap()[4], 4);
    }

    #[test]
    fn reference_error_pools_moments_and_rejects_invalid_paths() {
        // Two paths at each pixel: [1,3] and [0,0]. Standard errors 1,0.
        let blocks = [[2., 4., 0., 1.], [0., 0., 0., 1.]];
        assert_eq!(estimate(&blocks, 2).unwrap(), 0.5);
        assert_eq!(estimate(&[[0.; 4]], 2).unwrap(), 0.);
        assert!(estimate(&[[1., 1., 1., 1.]], 2).is_err());
    }
}
