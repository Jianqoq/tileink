//! Per-view ray extensions. Factories describe their inputs before the first
//! allocation. Sessions only record GPU work; the host submits and retires it.
use super::{DirectLighting, RaySettings, Renderer3D, invalid};
use crate::scene3d::sampling::scene::{
    FilterCamera, FilterPass, GpuTransport, GpuVisibility, PathSampling, RadianceCache, RayFilter,
    TransportMode, TransportReuse,
};
use crate::{
    NativeContext, NativeError, NativeShaderBatch, NativeShaderResource, NativeSubmission,
    NativeTexture, ShaderTextureFormat,
};
use std::time::Instant;

/// One reconstruction may precede any number of ordered scene-linear effects.
/// Filters consume matching visibility and split signals. Effects only require color.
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
    /// A filter may opt out of the separate screen material and attribute
    /// atlases when it gets all its guides from the lighting pass.
    fn needs_screen_materials(&self) -> bool {
        true
    }
    /// Whether the filter consumes diffuse and specular RGB separately.
    /// A filter that only uses combined radiance, hit distances and
    /// surface guides may opt out. Other plugins keep the full layout.
    fn needs_split_radiance(&self) -> bool {
        true
    }
    /// Opt into resolved first-hit sunlight for diffuse sheets. Only a
    /// single distance-only filter can request this layout. See
    /// [`TransportSignals::secondary`](crate::scene3d::sampling::scene::TransportSignals::secondary).
    fn separates_sunlight(&self) -> bool {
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
    pub primary: &'a GpuVisibility,
    pub transport: &'a GpuTransport,
    pub camera: FilterCamera,
    pub output: NativeShaderResource,
}

/// Allocate a viewport-sized RGBA16F texture for a filter's surface guides.
/// The contents are defined only on frames with a one-plane split atlas.
///
/// # Errors
/// Returns an error if the size or format is unsupported or allocation fails.
pub fn create_surface_target(
    ctx: &NativeContext,
    size: [u32; 2],
) -> Result<NativeTexture, NativeError> {
    ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba16Float)
}

/// Input attachments lent by a built-in reconstruction session.
///
/// Only the owning filter creates this handle. Adapters may forward it if
/// they consume precisely the same inputs and need no other frame data.
pub struct ReconstructionTargets<'a>(pub(in crate::native::scene3d) &'a FilterPass);

pub trait RayPass {
    /// Opt in to direct lighting writes for a sole built-in filter. Passes
    /// that read visibility or split radiance keep the default full layout.
    fn reconstruction_targets(&self) -> Option<ReconstructionTargets<'_>> {
        None
    }

    /// Optional direct destinations for a single distance-only filter.
    /// Return three distinct, viewport-sized RGBA16F textures in this order:
    /// world normal + roughness, diffuse albedo, and F0. The latter two
    /// use zero alpha. Allocate each with [`create_surface_target`] and retain
    /// them for the lifetime of this pass.
    ///
    /// The targets are written only when the split atlas has one plane.
    /// Otherwise, use the ordinary atlas. See `TransportSignals::split`.
    fn surface_targets(&self) -> Option<[&NativeTexture; 3]> {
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
    /// Additional viewport texture storage, excluding the host-owned output.
    fn scratch_bytes_per_pixel(&self) -> u32 {
        0
    }
}

impl RayPlugin for RayFilter {
    fn needs_screen_materials(&self) -> bool {
        false
    }
    fn needs_split_radiance(&self) -> bool {
        !matches!(self, Self::RayReconstruction(_))
    }
    fn separates_sunlight(&self) -> bool {
        matches!(self, Self::RayReconstruction(_))
    }
    fn name(&self) -> &'static str {
        "Ray filter"
    }
    fn stage(&self) -> RayStage {
        let rr = matches!(self, Self::RayReconstruction(_));
        RayStage::Filter {
            secondary_motion: rr,
            jitter: rr,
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
    /// Hybrid resolves multiple film locations around a stable pixel center.
    /// Sample zero owns the temporal reconstructor's motion and depth guides.
    pub subpixel_visibility: bool,
    pub split_signals: bool,
    pub cache: RadianceCache,
    pub direct: DirectLighting,
    pub passes: usize,
}
impl RayPlan {
    pub(super) fn resolve(
        s: RaySettings,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self, NativeError> {
        let mut filter = s.filter.map(|f| f.stage());
        if let Some(p) = plugins.first()
            && let role @ RayStage::Filter { .. } = p.stage()
        {
            if filter.is_some() {
                return Err(invalid("two ray filters requested"));
            }
            filter = Some(role);
        }
        let temporal = filter.is_some()
            || s.reuse != TransportReuse::Off
            || s.cache != RadianceCache::Native
            || s.path_guiding
            || (s.sampling == PathSampling::Adaptive
                && s.samples >= 3
                && s.adaptive_target_error > 0.);
        let secondary = s.secondary_motion.unwrap_or(matches!(
            filter,
            Some(RayStage::Filter {
                secondary_motion: true,
                ..
            })
        ));
        let motion = if secondary && filter.is_some() {
            RayMotion::Secondary
        } else if temporal {
            RayMotion::Primary
        } else {
            RayMotion::None
        };
        let direct = if s.supports_deferred_filter(filter.is_some()) {
            s.direct_lighting
        } else {
            DirectLighting::Integrated
        };
        let subpixel_visibility =
            s.mode == TransportMode::Hybrid && s.samples > 1 && s.cache == RadianceCache::Native;
        // A resolved pixel integrates the unshifted footprint. Advertising
        // the first sample's jitter would move that entire integral twice.
        let jitter =
            !subpixel_visibility && matches!(filter, Some(RayStage::Filter { jitter: true, .. }));
        Ok(Self {
            motion,
            jitter,
            subpixel_visibility,
            split_signals: filter.is_some(),
            cache: s.cache,
            direct,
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
        size: [u32; 2],
        builtin: Option<RayFilter>,
        plugins: &[Box<dyn RayPlugin>],
    ) -> Result<Self, NativeError> {
        let factories = builtin
            .as_ref()
            .map(|f| f as &dyn RayPlugin)
            .into_iter()
            .chain(plugins.iter().map(AsRef::as_ref));
        let mut active = Vec::new();
        for p in factories {
            active.push(Active {
                name: p.name(),
                pass: p.create(ctx, size)?,
                out: ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?,
            });
        }
        Ok(Self(active))
    }

    // Both the settings shortcut and the plugin factory create the same
    // pass. A third-party filter keeps the full public guide contract.
    pub(super) fn reconstruction(&self) -> Option<&FilterPass> {
        let [only] = self.0.as_slice() else {
            return None;
        };
        Some(only.pass.reconstruction_targets()?.0)
    }
    pub(super) fn surface_targets(&self) -> Result<Option<[NativeTexture; 3]>, NativeError> {
        let [only] = self.0.as_slice() else {
            return Ok(None);
        };
        let Some(planes) = only.pass.surface_targets() else {
            return Ok(None);
        };
        for (i, t) in planes.iter().enumerate() {
            if t.size != only.out.size
                || t.format != ShaderTextureFormat::Rgba16Float
                || t.array
                || t.layers != 1
                || !t.context.shares_device(&only.out.context)
                || planes[..i].iter().any(|other| t.aliases(other))
            {
                return Err(invalid("invalid filter surface targets"));
            }
        }
        Ok(Some(planes.map(Clone::clone)))
    }
    pub(super) fn history_index(&self) -> Option<u32> {
        self.0.iter().find_map(|a| a.pass.history_index())
    }
    pub(super) fn reset(&mut self) {
        for a in &mut self.0 {
            a.pass.reset();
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
    pub(super) fn submit<'a>(
        &'a mut self,
        primary: &GpuVisibility,
        transport: &'a GpuTransport,
        camera: FilterCamera,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<&'a NativeTexture, NativeError> {
        let mut color = transport
            .output()
            .ok_or_else(|| invalid("missing ray radiance"))?;
        for active in &mut self.0 {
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
            color = &active.out;
        }
        Ok(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene3d::sampling::scene::RayModel;
    #[test]
    fn deferred_caches_use_the_receiver_without_aliasing_coverage() {
        use crate::scene3d::sampling::scene::PathSchedule;
        for cache in [RadianceCache::Sharc, RadianceCache::Nrc { extent: 2. }] {
            let base = RaySettings {
                mode: TransportMode::Hybrid,
                direct_lighting: DirectLighting::Deferred,
                cache,
                schedule: PathSchedule::Local,
                ..Default::default()
            };
            for filter in [
                None,
                Some(RayFilter::Reblur),
                Some(RayFilter::Relax),
                Some(RayFilter::RayReconstruction(RayModel::Default)),
            ] {
                for samples in [1, 4, 40] {
                    let s = RaySettings {
                        filter,
                        samples,
                        ..base
                    };
                    let plan = RayPlan::resolve(s, &[]).unwrap();
                    assert_eq!(plan.direct, DirectLighting::Deferred);
                    assert_eq!(plan.cache, base.cache);
                    assert!(!plan.subpixel_visibility);
                    assert_ne!(plan.motion, RayMotion::None);
                    assert_eq!(
                        RayPlan::resolve(
                            RaySettings {
                                schedule: PathSchedule::Megakernel,
                                ..s
                            },
                            &[]
                        )
                        .unwrap()
                        .direct,
                        if samples <= 4 {
                            DirectLighting::Deferred
                        } else {
                            DirectLighting::Integrated
                        }
                    );
                }
            }
            for settings in [
                RaySettings {
                    mode: TransportMode::Path,
                    ..base
                },
                RaySettings {
                    indirect_denoise: [1.; 3],
                    ..base
                },
                RaySettings {
                    direct_lighting: DirectLighting::Integrated,
                    ..base
                },
            ] {
                assert_eq!(
                    RayPlan::resolve(settings, &[]).unwrap().direct,
                    DirectLighting::Integrated
                );
            }
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn shared_filter_targets_must_be_distinct_and_match_the_view() -> Result<(), NativeError> {
        struct Filter([NativeTexture; 3]);
        impl RayPass for Filter {
            fn surface_targets(&self) -> Option<[&NativeTexture; 3]> {
                Some(self.0.each_ref())
            }
            fn record(
                &mut self,
                _: &mut NativeShaderBatch,
                _: RayFrame<'_>,
            ) -> Result<(), NativeError> {
                unreachable!("target negotiation happens before recording")
            }
        }
        let api = if cfg!(feature = "dx12") {
            crate::NativeBackend::Dx12
        } else {
            crate::NativeBackend::Vulkan
        };
        let ctx = NativeContext::new(api, &crate::NativeContextOptions::default())?;
        let size = [11, 7];
        let out = ctx.create_texture_format(size, 1, false, ShaderTextureFormat::Rgba32Float)?;
        let active = |planes| Active {
            name: "filter",
            pass: Box::new(Filter(planes)),
            out: out.clone(),
        };
        let normal = create_surface_target(&ctx, size)?;
        let base = create_surface_target(&ctx, size)?;
        let f0 = create_surface_target(&ctx, size)?;
        let targets = |last| [normal.clone(), base.clone(), last];
        let mut chain = Chain(vec![active(targets(f0.clone()))]);
        let handles = chain.surface_targets()?.unwrap();
        assert!(
            handles[0].aliases(&normal) && handles[1].aliases(&base) && handles[2].aliases(&f0)
        );
        chain.0.push(active(targets(f0)));
        assert!(chain.surface_targets()?.is_none());
        for invalid in [
            normal.clone(),
            out.clone(),
            create_surface_target(&ctx, [7, 11])?,
        ] {
            assert!(
                Chain(vec![active(targets(invalid))])
                    .surface_targets()
                    .is_err()
            );
        }
        ctx.check_validation()
    }

    #[test]
    fn filters_negotiate_guides_before_allocation() {
        let raw = RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: DirectLighting::Deferred,
            ..RaySettings::default()
        };
        let bare = RayPlan::resolve(raw, &[]).unwrap();
        assert!(!bare.subpixel_visibility);
        assert_eq!(
            (bare.passes, bare.motion, bare.direct),
            (0, RayMotion::None, DirectLighting::Deferred)
        );
        for f in [
            RayFilter::Relax,
            RayFilter::Reblur,
            RayFilter::RayReconstruction(RayModel::Default),
        ] {
            assert_eq!(
                f.needs_split_radiance(),
                !matches!(f, RayFilter::RayReconstruction(_))
            );
            let registered: Vec<Box<dyn RayPlugin>> = vec![Box::new(f)];
            let s = RaySettings {
                filter: Some(f),
                ..raw
            };
            let plan = RayPlan::resolve(s, &[]).unwrap();
            assert_eq!(plan, RayPlan::resolve(raw, &registered).unwrap());
            assert!(RayPlan::resolve(s, &registered).is_err());
            assert_eq!(plan.direct, DirectLighting::Deferred);
            let film = RaySettings {
                samples: 40,
                schedule: crate::scene3d::sampling::scene::PathSchedule::Local,
                ..s
            };
            assert!(film.supports_deferred_direct());
            assert_eq!(
                RayPlan::resolve(film, &[]).unwrap().direct,
                DirectLighting::Deferred
            );
            for fallback in [
                RaySettings {
                    mode: TransportMode::Path,
                    ..film
                },
                RaySettings {
                    indirect_denoise: [1.; 3],
                    ..film
                },
                RaySettings {
                    sampling: PathSampling::Adaptive,
                    ..film
                },
                RaySettings {
                    caustics: true,
                    ..film
                },
                RaySettings {
                    path_guiding: true,
                    ..film
                },
            ] {
                assert_eq!(
                    RayPlan::resolve(fallback, &[]).unwrap().direct,
                    DirectLighting::Integrated
                );
            }
            assert!(plan.split_signals);
            assert_eq!(plan.jitter, matches!(f, RayFilter::RayReconstruction(_)));
            let multi = RaySettings { samples: 4, ..s };
            let still = RaySettings {
                single_frame: true,
                ..multi
            };
            assert!(!plan.subpixel_visibility);
            let continuous = RayPlan::resolve(multi, &[]).unwrap();
            assert!(continuous.subpixel_visibility);
            assert!(!continuous.jitter);
            assert_eq!(plan.motion, continuous.motion);
            assert!(RayPlan::resolve(still, &[]).unwrap().subpixel_visibility);
            assert_eq!(
                plan.motion,
                if plan.jitter {
                    RayMotion::Secondary
                } else {
                    RayMotion::Primary
                }
            );
            assert_eq!(
                RayPlan::resolve(
                    RaySettings {
                        secondary_motion: Some(false),
                        ..s
                    },
                    &[]
                )
                .unwrap()
                .motion,
                RayMotion::Primary
            );
        }
    }
}
