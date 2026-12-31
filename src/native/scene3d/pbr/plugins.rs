//! Per-view ray extensions. Factories describe their inputs before the first
//! allocation. Sessions only record GPU work; the host submits and retires it.
use super::{RayLightingRate, RaySettings, Renderer3D, invalid};
use crate::scene3d::sampling::scene::{
    FilterCamera, GpuTransport, GpuVisibility, PathSampling, RadianceCache, RayFilter,
    TransportMode,
};
use crate::{
    NativeContext, NativeError, NativeShaderBatch, NativeShaderResource, NativeSubmission,
    NativeTexture, ShaderTextureFormat,
};
use std::time::Instant;

/// One reconstruction may precede any number of ordered scene-linear effects.
/// Filters opt into split radiance or RTXPT guides. Effects only require color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RayStage {
    Filter {
        secondary_motion: bool,
        jitter: bool,
    },
    LinearEffect,
}

/// A factory is retained across resizes. Return stable metadata for its lifetime.
pub trait RayPlugin {
    fn name(&self) -> &'static str;
    fn stage(&self) -> RayStage;
    /// Whether this pass reads the screen-space hit atlas from `RayFrame::primary`.
    /// Opting out lets Path generate only reconstruction guides when no
    /// other pass needs the atlas. Camera and pose history remain available.
    fn needs_primary_hits(&self) -> bool {
        true
    }
    /// A filter may opt out of the separate screen material and attribute
    /// atlases when it gets all its guides from the lighting pass.
    fn needs_screen_materials(&self) -> bool {
        true
    }
    /// Request the public diffuse/specular atlas in addition to combined color.
    fn needs_split_radiance(&self) -> bool {
        true
    }
    /// Accept a resolved pixel with center depth and motion instead of a
    /// jittered projection when Path traces multiple samples per pixel.
    fn supports_path_coverage(&self) -> bool {
        false
    }
    /// Accept full-resolution guides with inverse-probability weighted
    /// lighting at a subset of pixels. Other filters require dense input.
    fn supports_sparse_lighting(&self) -> bool {
        false
    }
    /// # Errors
    /// Report unsupported hardware or allocation failures before recording.
    fn create(
        &self,
        device: &NativeContext,
        size: [u32; 2],
    ) -> Result<Box<dyn RayPass>, NativeError>;
}

/// Borrowed until the recording callback returns. The output is a separate
/// full-resolution RGBA32F target. Preserve valid sample fraction in alpha.
pub struct RayFrame<'a> {
    pub color: &'a NativeTexture,
    /// Only read the hit atlas if the plugin requests it with
    /// [`RayPlugin::needs_primary_hits`].
    pub primary: &'a GpuVisibility,
    pub transport: &'a GpuTransport,
    pub camera: FilterCamera,
    pub output: NativeShaderResource,
}

pub trait RayPass {
    /// Borrow a packed guide texture for optional inspection after submission.
    fn diagnostic_input(&self, _view: super::RayView) -> Option<&NativeTexture> {
        None
    }
    /// Write every pixel of frame.output. The host owns submission and waits.
    /// # Errors
    /// A recording failure aborts the frame and resets all sessions.
    fn record(
        &mut self,
        batch: &mut NativeShaderBatch,
        frame: RayFrame<'_>,
    ) -> Result<(), NativeError>;
    /// Commit pending history only after the queue accepts the batch.
    fn accepted(&mut self) {}
    /// Zero-based index of the last accepted frame in this temporal sequence.
    /// Stateless passes and passes without telemetry return None.
    fn history_index(&self) -> Option<u32> {
        None
    }
    /// Also called after a partial failure, including a later effect failing.
    fn reset(&mut self) {}
    /// The surface palette is unchanged except for emission factors. Temporal
    /// filters that track lighting changes may retain their camera history.
    fn emission_changed(&mut self) {
        self.reset();
    }
    /// Additional viewport texture storage, excluding the host-owned output.
    fn scratch_bytes_per_pixel(&self) -> u32 {
        0
    }
}

impl RayPlugin for RayFilter {
    fn needs_primary_hits(&self) -> bool {
        false
    }
    fn supports_sparse_lighting(&self) -> bool {
        true
    }

    fn needs_screen_materials(&self) -> bool {
        false
    }
    fn needs_split_radiance(&self) -> bool {
        false
    }
    fn name(&self) -> &'static str {
        "RTXPT Ray Reconstruction"
    }
    fn stage(&self) -> RayStage {
        RayStage::Filter {
            secondary_motion: true,
            jitter: true,
        }
    }
    fn create(&self, ctx: &NativeContext, size: [u32; 2]) -> Result<Box<dyn RayPass>, NativeError> {
        Ok(Box::new(crate::scene3d::sampling::scene::FilterPass::new(
            ctx, size, *self,
        )?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RayMotion {
    None,
    Primary,
    Secondary,
}

/// The active plan is available after successful rendering. Direct lighting
/// also depends on whether raster visibility succeeded for this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayPlan {
    pub motion: RayMotion,
    pub jitter: bool,
    /// Opted-in Path filters resolve multiple film locations.
    /// Sample zero owns the temporal reconstructor's motion and depth guides.
    pub subpixel_visibility: bool,
    pub split_signals: bool,
    pub cache: RadianceCache,
    pub passes: usize,
}
impl RayPlan {
    pub(super) fn resolve(
        s: RaySettings,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self, NativeError> {
        let mut filter = s.filter.map(|f| f.stage());
        let mut split_signals = false;
        let mut sparse = s.filter.is_some_and(|f| f.supports_sparse_lighting());
        let path_coverage = if let Some(p) = plugins.first()
            && let role @ RayStage::Filter { .. } = p.stage()
        {
            if filter.is_some() {
                return Err(invalid("two ray filters requested"));
            }
            filter = Some(role);
            split_signals = p.needs_split_radiance();
            sparse = p.supports_sparse_lighting();
            p.supports_path_coverage()
        } else {
            s.filter.is_some_and(|f| f.supports_path_coverage())
        };
        let temporal = filter.is_some()
            || s.path_guiding
            || (s.sampling == PathSampling::Adaptive
                && s.samples >= 3
                && s.adaptive_target_error > 0.);
        let secondary = matches!(
            filter,
            Some(RayStage::Filter {
                secondary_motion: true,
                ..
            })
        );
        if s.lighting_rate != RayLightingRate::Full && !(sparse && secondary && !split_signals) {
            return Err(invalid(
                "sparse lighting requires an RR-compatible filter with dense guides",
            ));
        }
        let motion = if secondary {
            RayMotion::Secondary
        } else if temporal {
            RayMotion::Primary
        } else {
            RayMotion::None
        };
        let subpixel_visibility = s.samples > 1 && s.mode == TransportMode::Path && path_coverage;
        // A resolved pixel integrates the unshifted footprint. Advertising
        // the first sample's jitter would move that entire integral twice.
        let jitter =
            !subpixel_visibility && matches!(filter, Some(RayStage::Filter { jitter: true, .. }));
        Ok(Self {
            motion,
            jitter,
            subpixel_visibility,
            split_signals,
            cache: s.cache,
            passes: plugins.len() + usize::from(s.filter.is_some()),
        })
    }
}

impl Renderer3D {
    /// Register in execution order. An empty vector removes all extensions.
    /// Existing RaySettings.filter remains supported and precedes linear effects.
    /// # Errors
    /// Duplicate names and late filters leave the current viewport untouched.
    pub fn set_ray_plugins(&mut self, plugins: Vec<Box<dyn RayPlugin>>) -> Result<(), NativeError> {
        for (i, p) in plugins.iter().enumerate() {
            if p.name().trim().is_empty()
                || plugins[..i].iter().any(|q| q.name() == p.name())
                || (i > 0 && matches!(p.stage(), RayStage::Filter { .. }))
            {
                return Err(invalid("invalid ray plugin name or order"));
            }
        }
        if !self.ray_plugins.is_empty() || !plugins.is_empty() {
            self.rays = None;
            self.ray_plugins = plugins;
        }
        Ok(())
    }
}

struct Active {
    name: &'static str,
    pass: Box<dyn RayPass>,
    out: NativeTexture,
}

pub(super) struct Chain(Vec<Active>);
impl Chain {
    pub(super) fn new(
        ctx: &NativeContext,
        film: crate::native::scene3d::resolution::Plan,
        builtin: Option<RayFilter>,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self, NativeError> {
        let size = film.output;
        let mut active = Vec::new();
        if let Some(method) = builtin {
            let pass =
                crate::scene3d::sampling::scene::FilterPass::with_resolution(ctx, film, method)?;
            active.push(Active {
                name: method.name(),
                pass: Box::new(pass),
                out: ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?,
            });
        }
        for p in plugins {
            active.push(Active {
                name: p.name(),
                pass: p.create(ctx, size)?,
                out: ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?,
            });
        }
        Ok(Self(active))
    }

    pub(super) fn diagnostic_input(&self, view: super::RayView) -> Option<&NativeTexture> {
        self.0.iter().find_map(|a| a.pass.diagnostic_input(view))
    }
    pub(super) fn history_index(&self) -> Option<u32> {
        self.0.iter().find_map(|a| a.pass.history_index())
    }
    pub(super) fn reset(&mut self) {
        for a in &mut self.0 {
            a.pass.reset();
        }
    }
    pub(super) fn emission_changed(&mut self) {
        for a in &mut self.0 {
            a.pass.emission_changed();
        }
    }
    pub(super) fn bytes_per_pixel(&self) -> u64 {
        self.0
            .iter()
            .map(|a| 16 + u64::from(a.pass.scratch_bytes_per_pixel()))
            .sum()
    }
    pub(super) fn output<'a>(&'a self, transport: &'a GpuTransport) -> Option<&'a NativeTexture> {
        self.0
            .last()
            .map_or_else(|| transport.output(), |a| Some(&a.out))
    }
    pub(super) fn submit_pass(
        &mut self,
        index: usize,
        primary: &GpuVisibility,
        transport: &GpuTransport,
        camera: FilterCamera,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<(), NativeError> {
        let (before, after) = self.0.split_at_mut(index);
        let active = &mut after[0];
        let color = before
            .last()
            .map_or_else(|| transport.output(), |pass| Some(&pass.out))
            .ok_or_else(|| invalid("missing ray radiance"))?;
        let start = Instant::now();
        let mut batch = NativeShaderBatch::new(&active.out.context);
        let output = batch.overwrite_texture(&active.out)?;
        active.pass.record(
            &mut batch,
            RayFrame {
                color,
                primary,
                transport,
                camera,
                output,
            },
        )?;
        if !batch.batch.has_shader_writer(output.0) {
            return Err(invalid("ray plugin did not write output"));
        }
        jobs.push(batch.submit()?.measured(active.name, start, 0));
        active.pass.accepted();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene3d::sampling::scene::RayModel;

    #[test]
    fn sparse_lighting_requires_opt_in_from_the_resolved_filter() {
        let method = RayFilter::Rtxpt(RayModel::F);
        let base = RaySettings::default();
        assert_eq!(base.lighting_rate, RayLightingRate::Full);
        for percent in [25, 50, 75] {
            let rate = RayLightingRate::from_percent(percent).unwrap();
            assert_eq!(rate.percent(), percent);
            let s = RaySettings {
                lighting_rate: rate,
                ..base
            };
            assert!(RayPlan::resolve(s, &[]).is_err());
            let plugin = RayPlan::resolve(s, &[Box::new(method)]).unwrap();
            let direct = RayPlan::resolve(
                RaySettings {
                    filter: Some(method),
                    ..s
                },
                &[],
            )
            .unwrap();
            assert_eq!(plugin, direct);
            assert_eq!(direct.motion, RayMotion::Secondary);
        }
        for percent in [0, 1, 24, 26, 33, 99, 101, u32::MAX] {
            assert!(RayLightingRate::from_percent(percent).is_none());
        }
    }

    #[test]
    fn rtxpt_keeps_a_single_jittered_guide_sample_without_split_radiance() {
        for samples in [1, 4] {
            let settings = RaySettings {
                mode: TransportMode::Path,
                samples,
                ..RaySettings::default()
            };
            let method = RayFilter::Rtxpt(RayModel::F);
            let plan = RayPlan::resolve(settings, &[Box::new(method)]).unwrap();
            assert_eq!(
                plan,
                RayPlan::resolve(
                    RaySettings {
                        filter: Some(method),
                        ..settings
                    },
                    &[]
                )
                .unwrap()
            );
            assert_eq!(plan.motion, RayMotion::Secondary);
            assert!(plan.jitter && !plan.subpixel_visibility);
            assert!(!plan.split_signals);
        }
    }

    #[test]
    fn filters_negotiate_guides_before_allocation() {
        let raw = RaySettings::default();
        let bare = RayPlan::resolve(raw, &[]).unwrap();
        assert!(!bare.subpixel_visibility);
        assert_eq!((bare.passes, bare.motion), (0, RayMotion::None));
        for f in [
            RayFilter::Rtxpt(RayModel::Default),
            RayFilter::Rtxpt(RayModel::F),
        ] {
            let registered: Vec<Box<dyn RayPlugin>> = vec![Box::new(f)];
            let s = RaySettings {
                filter: Some(f),
                ..raw
            };
            let plan = RayPlan::resolve(s, &[]).unwrap();
            assert_eq!(plan, RayPlan::resolve(raw, &registered).unwrap());
            assert!(RayPlan::resolve(s, &registered).is_err());
            assert!(!plan.split_signals);
            assert!(plan.jitter);
            let multi = RaySettings { samples: 4, ..s };
            let still = RaySettings {
                single_frame: true,
                ..multi
            };
            assert!(!plan.subpixel_visibility);
            let continuous = RayPlan::resolve(multi, &[]).unwrap();
            assert_eq!(plan, continuous);
            assert_eq!(plan, RayPlan::resolve(still, &[]).unwrap());
            assert_eq!(plan.motion, RayMotion::Secondary);
        }
    }
}
