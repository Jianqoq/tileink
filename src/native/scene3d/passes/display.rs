//! Shared scene-linear HDR display and exposure pass.
use super::{RayMetering, Result, invalid, meter::Histogram};
use crate::NativeShaderResource;
use crate::native::runtime::compute::{ComputeBatch, SurfacePool};
use crate::scene3d::passes::dispatch;
use crate::{
    NativeContext, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderExtent, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use std::{cell::RefCell, rc::Rc, time::Instant};

/// SDR response curve applied before the single linear-to-sRGB conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Deserialize))]
pub enum RayToneMap {
    /// Tileink's original ACES approximation.
    #[default]
    Aces,
    /// Hable filmic response with a softer toe.
    Hable,
}

/// Post-reconstruction settings for the native ray viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(
    any(feature = "dx12", feature = "vulkan"),
    derive(serde::Deserialize),
    serde(default, deny_unknown_fields)
)]
pub struct RayDisplay {
    pub tone_map: RayToneMap,
    /// Optional [minimum, maximum] automatic gain in stops before compensation.
    /// Uses the basic log average unless a histogram profile is selected.
    /// Total gain in automatic mode is limited to +/-6 stops.
    pub auto_exposure: Option<[f32; 2]>,
}

impl RayDisplay {
    pub(in crate::native::scene3d) fn validate(self) -> Result<()> {
        if let Some([lo, hi]) = self.auto_exposure
            && !(lo.is_finite() && hi.is_finite() && lo <= hi)
        {
            return Err(invalid("invalid automatic exposure limits"));
        }
        Ok(())
    }
}

/// Persistent exposure state and display pipeline for one view.
pub struct Display {
    settings: RayDisplay,
    pipeline: ShaderPipeline,
    histogram: Option<(RayMetering, Histogram)>,
    // The viewport owns the meter scratch. Only adaptive views retain a reading.
    // A new batch can lease only textures no longer pinned by a submission.
    surfaces: Rc<RefCell<SurfacePool>>,
}
impl Display {
    /// Create the display pass for an output extent.
    ///
    /// # Errors
    /// Returns an error if the pipeline or exposure resources cannot be created.
    pub fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        settings: RayDisplay,
        profile: Option<RayMetering>,
    ) -> Result<Self> {
        let profile = settings.auto_exposure.and(profile);
        Ok(Self {
            settings,
            pipeline: pipeline(size, settings, false, profile.is_some())?,
            histogram: profile
                .map(|p| Histogram::new(ctx, size).map(|h| (p, h)))
                .transpose()?,
            surfaces: Rc::new(RefCell::new(SurfacePool::new(ctx))),
        })
    }
    pub(super) fn parameters(&self, color: &NativeTexture, exposure: f32) -> Vec<u8> {
        let [lo, hi] = self.settings.auto_exposure.unwrap_or_default();
        let (w, h) = color.size();
        let [mw, mh] = meter_size([w, h]);
        bytemuck::bytes_of(&[exposure, lo, hi, 1.0 / (mw as f32 * mh as f32)]).to_vec()
    }
    pub(in crate::native::scene3d) fn update(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        settings: RayDisplay,
        profile: Option<RayMetering>,
    ) -> Result<()> {
        let profile = settings.auto_exposure.and(profile);
        if self.histogram() != profile.is_some() {
            *self = Self::new(ctx, size, settings, profile)?;
            return Ok(());
        }
        if self.settings.tone_map != settings.tone_map
            || self.settings.auto_exposure.is_some() != settings.auto_exposure.is_some()
        {
            self.pipeline = pipeline(size, settings, false, self.histogram())?;
        }
        if let (Some((old, _)), Some(p)) = (&mut self.histogram, profile) {
            *old = p;
        }
        self.settings = settings;
        Ok(())
    }

    pub(in crate::native::scene3d) const fn histogram(&self) -> bool {
        self.histogram.is_some()
    }

    pub(in crate::native::scene3d) fn reset_exposure(&self) {
        if let Some((_, h)) = &self.histogram {
            h.reset();
        }
    }

    pub(in crate::native::scene3d) fn input(
        &self,
        b: &mut NativeShaderBatch,
        color: &NativeTexture,
        source: NativeShaderResource,
        exposure: f32,
        now: Option<Instant>,
    ) -> Result<NativeShaderResource> {
        if let Some((profile, h)) = &self.histogram {
            let [lo, hi] = self.settings.auto_exposure.unwrap_or_default();
            h.record(b, source, *profile, [exposure, lo, hi], now)
        } else {
            b.buffer(self.parameters(color, exposure))
        }
    }

    /// Record the display transform with a prepared exposure input.
    ///
    /// # Errors
    /// Returns a resource or pipeline recording error.
    pub fn record(
        &self,
        batch: &mut NativeShaderBatch,
        exposure: NativeShaderResource,
        source: NativeShaderResource,
        target: &NativeTexture,
    ) -> Result<()> {
        let target = batch.overwrite_texture(target)?;
        dispatch(batch, &self.pipeline, &[exposure, source, target])
    }
}

// Meter a bilinearly resampled image. For each axis, keep the largest
// power of two that fits the source without upsampling it.
fn meter_size([w, h]: [u32; 2]) -> [u32; 2] {
    [w, h].map(|n| 1 << n.max(1).ilog2())
}

/// Submit display conversion of one HDR input to the supplied output.
///
/// # Errors
/// Returns an error if the resources cannot be bound or the batch cannot be submitted.
pub fn submit(
    encode: &Display,
    ctx: &NativeContext,
    color: &NativeTexture,
    exposure: f32,
    target: &NativeTexture,
    jobs: &mut Vec<NativeSubmission>,
    live: bool,
) -> Result<()> {
    let start = Instant::now();
    let mut b = NativeShaderBatch {
        context: ctx.clone(),
        batch: ComputeBatch::with_surfaces(Rc::clone(&encode.surfaces)),
    };
    let source = b.import_texture(color)?;
    let exposure = encode.input(&mut b, color, source, exposure, live.then_some(start))?;
    encode.record(&mut b, exposure, source, target)?;
    jobs.push(b.submit()?.measured("Ray display", start, 0));
    if live && let Some((_, h)) = &encode.histogram {
        h.publish(start);
    }
    Ok(())
}

pub(in crate::native::scene3d) fn pass(
    source: String,
    group: [u32; 3],
    grid: [u32; 3],
    args: &[(&str, B, usize)],
) -> Result<ShaderPass> {
    let bindings = args
        .iter()
        .enumerate()
        .map(|(slot, &(name, kind, _))| ShaderBinding {
            slot: slot as u32,
            name: name.into(),
            kind,
        })
        .collect();
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source),
            metal: None,
        },
        "main",
        group,
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))?;
    Ok(ShaderPass {
        kernel,
        bindings: args
            .iter()
            .enumerate()
            .map(|(slot, arg)| (slot as u32, arg.2))
            .collect(),
        dispatch: ShaderDispatch::Groups(grid),
    })
}

pub(in crate::native::scene3d) fn pipeline(
    [w, h]: [u32; 2],
    settings: RayDisplay,
    compare: bool,
    histogram: bool,
) -> Result<ShaderPipeline> {
    let mut resources: Vec<_> = [
        if histogram {
            R::Texture(F::Rgba32Float)
        } else {
            R::Buffer
        },
        R::Texture(F::Rgba32Float),
        R::Texture(F::Rgba8Unorm),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, kind)| ShaderResource::External { index, kind })
    .collect();
    let mut passes = Vec::new();
    let mut output = vec![
        ("Params", B::Uniform(16), 0),
        ("source", B::Texture, 1),
        ("display", B::WriteTexture(F::Rgba8Unorm), 2),
    ];
    let mut defines = String::new();
    if histogram {
        output[0] = ("gain", B::Texture, 0);
        defines.push_str("#define HISTOGRAM_EXPOSURE 1\n");
    } else if settings.auto_exposure.is_some() {
        let meter = include_str!("../../../shaders/sampling/scene/ray_meter.hlsl");
        let tiles = meter_size([w, h]).map(|n| n.div_ceil(16));
        for size in [tiles, [1, 1]] {
            resources.push(ShaderResource::Texture {
                extent: ShaderExtent::Fixed(size),
                format: F::R32Float,
            });
        }
        resources.push(ShaderResource::Sampler(crate::ShaderSampler::Linear));
        passes.push(pass(
            meter.into(),
            [16, 16, 1],
            [tiles[0], tiles[1], 1],
            &[
                ("source", B::Texture, 1),
                ("tile", B::WriteTexture(F::R32Float), 3),
                ("bilinear", B::Sampler, 5),
            ],
        )?);
        passes.push(pass(
            format!("#define RESOLVE_METER 1\n{meter}"),
            [256, 1, 1],
            [1, 1, 1],
            &[
                ("sums", B::Texture, 3),
                ("gain", B::WriteTexture(F::R32Float), 4),
                ("Params", B::Uniform(16), 0),
            ],
        )?);
        output[0] = ("gain", B::Texture, 4);
        defines.push_str("#define AUTO_EXPOSURE 1\n");
    }
    if compare {
        // External slots 3 and 4 follow the ordinary exposure / color / result
        // inputs. Meter the live source only, independent of the divider.
        defines.push_str("#define REFERENCE_PREVIEW 1\n");
        output.push(("referenceFilm", B::Texture, resources.len()));
        resources.push(ShaderResource::External {
            index: 3,
            kind: R::Texture(F::Rgba32Float),
        });
        output.push(("Comparison", B::Uniform(32), resources.len()));
        resources.push(ShaderResource::External {
            index: 4,
            kind: R::Buffer,
        });
    }
    if settings.tone_map == RayToneMap::Hable {
        defines.push_str("#define HABLE 1\n");
    }
    defines.push_str(include_str!(
        "../../../shaders/sampling/scene/ray_output.hlsl"
    ));
    passes.push(pass(
        defines,
        [8, 8, 1],
        [w.div_ceil(8), h.div_ceil(8), 1],
        &output,
    )?);
    ShaderPipeline::new(resources, passes).map_err(|e| invalid(&e.to_string()))
}
