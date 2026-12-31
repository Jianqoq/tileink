//! Path and Reference share exactly one radiance kernel. Only primary
//! visibility, frame addressing and ownership of next-event samples differ.
use super::{
    GpuLights, GpuReferenceTracer, GpuVisibility, QueryView, ReferenceSettings, Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportMode {
    /// Trace independent camera and continuation rays.
    #[default]
    Path,
    /// Independent jittered camera addresses, no history, fixed frame zero.
    Reference,
}

#[derive(Clone, Copy, Debug)]
pub struct TransportSettings {
    pub mode: TransportMode,
    pub frame: u32,
    pub rays: ReferenceSettings,
}
impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            frame: 0,
            rays: ReferenceSettings {
                samples: 1,
                ..Default::default()
            },
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs {
    pub frame_seeds: Option<super::radiance::FrameSeeds>,
    pub settings: TransportSettings,
}

/// Unfiltered GPU inputs from a single, matching visibility generation.
pub struct TransportSignals<'a> {
    /// Six full-resolution rows of planes, top to bottom: diffuse and
    /// specular radiance (alpha = energy-weighted hit distance), world
    /// normal/roughness, diffuse albedo, F0 and unfiltered emission.
    pub split: Option<&'a NativeTexture>,
    /// Current-frame RTXPT guides when secondary motion is requested.
    /// Use bit loads on the packed atlas. A set sign bit in the third
    /// plane's W marks primary surface replacement. In this case plane
    /// one's W holds half roughness and emission R (low, high). Plane
    /// three's W holds half emission G and B with the tag bit cleared.
    pub rtxpt: Option<&'a NativeTexture>,
    /// Linear combined radiance and valid sample fraction.
    pub radiance: &'a NativeTexture,
    /// Planes contain normal/depth, face/barycentrics, motion and world position.
    pub visibility: &'a NativeTexture,
    /// Full or core material atlas with linear base color, roughness and normal.
    pub materials: &'a NativeTexture,
}

/// Selects the independent path estimator. The offline reference always
/// uses Independent to keep the comparison free of shared sampling errors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum PathSampling {
    #[default]
    Independent,
    /// Independently scrambled 2D Sobol nets. Increasing the fixed sample
    /// count preserves earlier draws for the same pixel, frame and domain.
    Stratified,
    /// At 3+ SPP, reduce budgets under a predicted error target and
    /// redistribute spare samples by material risk and segment count.
    Adaptive,
    /// Owen nets with a spatiotemporal blue-noise digital shift for early vertices.
    BlueNoise,
}
/// Launch preference for a Local path. Both entries use inline ray
/// queries, identical sampling and the same denoiser targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathEntry {
    /// Does not require a ray-tracing pipeline or a shader binding table.
    #[default]
    Compute,
    /// Request a ray-generation dispatch for compatible kernels. Unsupported
    /// devices, workgroup algorithms and oversized grids stay on compute.
    RayGeneration,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl PathEntry {
    pub(super) fn resolve(self, supports_rays: impl FnOnce() -> bool) -> Self {
        if self == Self::RayGeneration && supports_rays() {
            self
        } else {
            Self::Compute
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "The sampling, output and guide switches are orthogonal."
)]
pub struct GpuTransport {
    cache: super::RadianceCache,
    /// Split diffuse-to-glossy paths at their first relay. Optional because
    /// extra suffix draws cost GPU time even when the light is not visible.
    pub caustic_splitting: bool,
    /// World-space search radius in metres. Zero disables photon emission.
    /// With merging off, deposits only guide the camera proposal.
    pub photon_radius: f32,
    /// Experimental finite-area emitter connections and surface merging.
    /// Requires a positive `photon_radius`, no
    /// caustic splitting and no radiance cache.
    /// The finite merge radius introduces bias. Disabled by default.
    pub vertex_merging: bool,
    /// Two or four independent suffixes share one pixel sample and its prefix.
    pub caustic_branches: u32,
    /// Emit guide-aligned diffuse and specular signals.
    pub split_signals: bool,
    /// Produce current-frame RTXPT guides for a standalone `RayFilter::Rtxpt`.
    /// Viewport pipelines select this automatically.
    pub rtxpt_guides: bool,
    /// Learn a world-space diffuse direction from nearby previous receivers.
    pub path_guiding: bool,
    /// Include the discrete selection mass in both power-heuristic weights.
    pub joint_mis: bool,
    pub sampling: PathSampling,
    /// Target standard error of log2(1 + luminance). Zero keeps the full
    /// stratified budget. The estimate is based only on earlier frames.
    pub adaptive_target_error: f32,
    core: GpuReferenceTracer,
    guides: Option<(std::rc::Weak<()>, u64)>,
}
impl GpuTransport {
    pub const DEFAULT_ADAPTIVE_TARGET_ERROR: f32 = 0.01;

    /// Prefer an entry for the next compatible dispatch. Does not change
    /// sampling or discard scene resources or temporal history.
    pub const fn set_path_entry(&mut self, entry: PathEntry) {
        self.core.path_entry = entry;
        self.core.queued_entry = entry;
    }

    /// Select by workload again after an explicit entry override.
    pub const fn clear_path_entry(&mut self) {
        self.core.path_entry = PathEntry::Compute;
        self.core.queued_entry = PathEntry::RayGeneration;
    }

    /// Configure path sampling without altering the material and geometry bindings.
    /// # Errors
    /// Rejects invalid probabilities, budgets and cache settings before applying the edit.
    pub fn set_path_tuning(&mut self, tuning: super::PathTuning) -> Result<()> {
        if self.core.tuning != tuning {
            tuning.validate()?;
            self.core.apply_tuning(tuning);
        }
        Ok(())
    }

    /// Entry used for the most recently published radiance image.
    #[must_use]
    pub fn active_entry(&self) -> Option<PathEntry> {
        self.core.active_entry()
    }

    /// Opt in to timing multi-submit renders. Waiting on the last submission
    /// covers earlier work, but its timestamp range does not include it.
    pub fn capture_chunks(&mut self, enabled: bool) {
        self.core.chunks = enabled.then(Vec::new);
    }
    /// Earlier integration batches in order, excluding the final submission.
    pub fn drain_chunks(&mut self) -> impl Iterator<Item = NativeSubmission> + '_ {
        self.core.chunks.iter_mut().flat_map(|jobs| jobs.drain(..))
    }

    /// # Errors
    /// Returns allocation errors from the floating-point accumulation images.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        Ok(Self {
            cache: super::RadianceCache::Native,
            caustic_splitting: false,
            photon_radius: 0.,
            vertex_merging: false,
            caustic_branches: 2,
            split_signals: false,
            rtxpt_guides: false,
            path_guiding: false,
            joint_mis: true,
            sampling: PathSampling::default(),
            adaptive_target_error: Self::DEFAULT_ADAPTIVE_TARGET_ERROR,
            core: GpuReferenceTracer::new(primary)?,
            guides: None,
        })
    }
    /// # Errors
    /// Returns an error for stale geometry, invalid path bounds or a GPU failure.
    pub fn render(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        self.core.joint_mis = self.joint_mis;
        self.guides = None;
        let frame_seeds = if settings.mode == TransportMode::Reference {
            None
        } else {
            let side = self.core.tuning.sharc.update_side;
            self.cache
                .frame_seeds_with_rate(primary.extent().1, 100. / (side * side) as f32)?
        };
        // The disjoint cache passes still own exactly one vote per pixel.
        self.core.nee_feedback = settings.mode == TransportMode::Path
            && self.sampling == PathSampling::Stratified
            && self.joint_mis
            && !self.caustic_splitting
            && !self.path_guiding
            && !self.vertex_merging
            && self.photon_radius <= 0.;
        if frame_seeds.is_some()
            && (settings.mode != TransportMode::Path
                || settings.rays.samples != 1
                || settings.rays.max_bounces < 2
                || self.sampling != super::PathSampling::Stratified
                || self.caustic_splitting
                || self.path_guiding
                || self.vertex_merging
                || self.photon_radius > 0.)
        {
            return Err(invalid(
                "frame cache requires independent single-sample Local paths",
            ));
        }
        if self.rtxpt_guides && settings.mode == TransportMode::Reference {
            return Err(invalid("RTXPT requires Path transport"));
        }
        self.core.split = self.split_signals && settings.mode != TransportMode::Reference;
        self.core.guiding = self.path_guiding && settings.mode != TransportMode::Reference;
        self.core.rtxpt = self.rtxpt_guides;
        self.core.vertex_merging = self.vertex_merging && settings.mode != TransportMode::Reference;
        self.core.photon_radius = if settings.mode == TransportMode::Reference {
            0.
        } else {
            self.photon_radius
        };
        self.core.caustics = if self.caustic_splitting && settings.mode != TransportMode::Reference
        {
            self.caustic_branches
        } else {
            1
        };
        self.core.sampling = self.sampling;
        self.core.adaptive_target_error = self.adaptive_target_error;
        let job = self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                frame_seeds,
                settings,
            },
            None,
        )?;
        if self.core.split || self.core.rtxpt {
            self.guides = Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
        }
        Ok(job)
    }
    /// Log luminance mean, temporal variance, effective age and number of
    /// paths allocated before optional caustic splitting. Only when
    /// adaptive allocation is active (3+ SPP with a positive target).
    #[must_use]
    pub fn allocation_history(&self) -> Option<&NativeTexture> {
        self.core.output()?;
        Some(&self.core.adaptive.as_ref()?.moments.samples[0])
    }
    /// Select independent paths or reuse diffuse light via ORCA, `SHaRC` or both.
    pub const fn set_cache(&mut self, cache: super::RadianceCache) {
        self.cache = cache;
    }
    /// Request optional RTXGI neural caching. Unsupported configurations trace normally.
    pub const fn set_nrc(&mut self, enabled: bool) {
        self.core.nrc_requested = enabled;
    }
    /// True only after a successful SDK submission.
    #[must_use]
    pub const fn nrc_active(&self) -> bool {
        self.core.nrc_active()
    }
    pub(in crate::native::scene3d) fn set_layers(&mut self, enabled: bool) {
        self.core.layers_requested = enabled;
        if !enabled {
            self.core.layers = None;
        }
    }
    pub(in crate::native::scene3d) const fn layers(&self) -> Option<&NativeTexture> {
        self.core.layers.as_ref()
    }
    pub(in crate::native::scene3d) const fn set_subpixel(&mut self, enabled: bool) {
        self.core.subpixel = enabled;
    }
    pub(in crate::native::scene3d) const fn set_roulette(&mut self, scale: Option<f32>) {
        self.core.roulette_scale = scale;
    }
    pub(in crate::native::scene3d) const fn set_thin_glass_direct_lighting(
        &mut self,
        enabled: bool,
    ) {
        self.core.thin_glass_direct_lighting = enabled;
    }
    pub(in crate::native::scene3d) const fn set_lighting_rate(&mut self, quarters: u32) {
        self.core.lighting_quarters = quarters;
    }
    pub(in crate::native::scene3d) fn accumulation_bytes(&self) -> u64 {
        self.core.accumulation_bytes()
    }
    /// Number of consecutive frames with an available NEE-AT bank.
    #[must_use]
    pub fn nee_at_history_index(&self) -> Option<u32> {
        self.core.nee_at_history_index()
    }
    /// Linear RGB, fraction of valid samples in alpha. No temporal filtering.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.core.output()
    }
    /// Only the visibility generation used for the first sample supplies
    /// valid guides. External G-buffers have no matching generation here.
    #[must_use]
    pub fn signals<'a>(&'a self, primary: &'a GpuVisibility) -> Option<TransportSignals<'a>> {
        if !self.matches_primary(primary) {
            return None;
        }
        Some(TransportSignals {
            split: self.core.guides(),
            rtxpt: self.rtxpt_atlas(),
            radiance: self.output()?,
            visibility: primary.hits(),
            materials: primary.current_materials()?,
        })
    }
    pub(super) fn matches_primary(&self, primary: &GpuVisibility) -> bool {
        self.guides.as_ref().is_some_and(|(stream, serial)| {
            stream.ptr_eq(&std::rc::Rc::downgrade(&primary.stream)) && *serial == primary.serial
        })
    }
    pub(super) const fn rtxpt_atlas(&self) -> Option<&NativeTexture> {
        self.core.rtxpt_atlas.as_ref()
    }
}
