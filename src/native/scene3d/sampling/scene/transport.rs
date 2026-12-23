//! All three modes share exactly one radiance kernel. Only primary
//! visibility, frame addressing and ownership of next-event samples differ.
use super::{
    GpuLights, GpuReferenceTracer, GpuVisibility, QueryView, ReferenceSettings, Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportMode {
    /// Reuse the visibility pass, trace secondary rays.
    Hybrid,
    /// Trace independent camera and continuation rays.
    #[default]
    Path,
    /// Independent jittered camera addresses, no history, fixed frame zero.
    Reference,
}

/// Joint direct and indirect path resampling. One camera path per
/// pixel, optional reciprocal spatial pairs and bounded temporal reuse.
/// Leave `RaySettings::restir_pt` at None for independent paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestirPtEnhanced {
    /// Maximum confidence of a reprojected reservoir, in [0, 255].
    /// Zero disables history and its allocations.
    pub max_history: u32,
    /// Share a path with a reciprocal partner in the same workgroup.
    pub spatial_reuse: bool,
}

impl Default for RestirPtEnhanced {
    fn default() -> Self {
        Self {
            max_history: 1,
            spatial_reuse: true,
        }
    }
}

impl RestirPtEnhanced {
    pub(in crate::native::scene3d) fn validate(self) -> Result<()> {
        if self.max_history > 255 || (self.max_history == 0 && !self.spatial_reuse) {
            return Err(invalid(
                "ReSTIR PT requires spatial reuse or 1..=255 history",
            ));
        }
        Ok(())
    }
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
pub(super) struct Inputs<'a> {
    pub frame_seeds: Option<super::radiance::FrameSeeds>,
    pub settings: TransportSettings,
    pub raster: Option<&'a NativeTexture>,
    pub filter: Option<super::FilterInputs<'a>>,
}

/// Unfiltered GPU inputs from a single, matching visibility generation.
/// This does not pretend a combined signal is a demodulated NRD signal.
pub struct TransportSignals<'a> {
    /// Six full-resolution rows of planes, top to bottom: diffuse and
    /// specular radiance (alpha = energy-weighted hit distance), world
    /// normal/roughness, diffuse albedo, F0 and unfiltered emission.
    /// Multisample Hybrid reconstruction appends an off-surface RGB
    /// contribution and the signed guide coverage. Its magnitude is the
    /// fraction on the guide. Negative indicates only directly visible
    /// emission or sky, with no scattered radiance in any sample.
    /// A single filter opting out of split RGB may instead receive four
    /// planes for 1 SPP Local: diffuse/specular distance in xy, normal and
    /// roughness, albedo, and F0 with the dominant specular distance.
    /// With optional `RayPass::surface_targets` the atlas can shrink to
    /// just the first plane. Read the dominant hit distance from the
    /// second plane of secondary (w) in this case.
    pub split: Option<&'a NativeTexture>,
    /// Reflection xy and refraction zw in pixels, then surface and target
    /// identities. Magnitudes >= 1e5 reject history at a cut or disocclusion.
    /// Only for a single filter opting into `RayPlugin::separates_sunlight`
    /// with a one-plane split atlas, a negative receiver ID instead marks
    /// an untracked rough sheet. The remaining three channels are its
    /// scene-linear, visible direct sunlight, already included in radiance.
    /// It has no dominant optical hit. All other IDs retain their meaning.
    pub secondary: Option<&'a NativeTexture>,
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
/// Launch preference for a fused Local path. Both entries use inline ray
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

/// All schedules use identical camera samples and scattering equations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathSchedule {
    #[default]
    Megakernel,
    /// Pack surviving paths within 40x40 regions in all transport modes.
    /// Trades auxiliary GPU memory for denser continuation waves. Depths
    /// below two have no eligible suffix and use the megakernel. Compatible
    /// single-sample filtered surface paths can run in one compute dispatch.
    /// Vulkan can also fuse cutout paths. Fused schedules report
    /// `Megakernel` through `active_schedule`, independently of the entry.
    Local,
    /// Compact surviving paths and launch the next bounce indirectly.
    Wavefront,
    /// Sort first-hit extensions by material, batch shadow queries and fuse the sparse tail.
    Sorted,
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "The sampling, output and guide switches are orthogonal."
)]
pub struct GpuTransport {
    pub schedule: PathSchedule,
    cache: super::RadianceCache,
    /// Optional path reuse for a single stratified Path sample.
    pub restir_pt: Option<RestirPtEnhanced>,
    /// Split diffuse-to-glossy paths at their first relay. Optional because
    /// extra suffix draws cost GPU time even when the light is not visible.
    pub caustic_splitting: bool,
    /// World-space search radius in metres. Zero disables photon emission.
    /// With merging off, deposits only guide the camera proposal.
    pub photon_radius: f32,
    /// Experimental finite-area emitter connections and surface merging.
    /// Requires a positive `photon_radius`, Megakernel or Local scheduling, no
    /// caustic splitting and no radiance cache.
    /// The finite merge radius introduces bias. Disabled by default.
    pub vertex_merging: bool,
    /// Two or four independent suffixes share one pixel sample and its prefix.
    pub caustic_branches: u32,
    /// Emit guide-aligned diffuse and specular signals. Viewport Hybrid
    /// keeps other surfaces separate when sampling across a pixel.
    /// Off by default to avoid auxiliary allocations.
    pub split_signals: bool,
    /// Track virtual images through smooth dielectric and metal interfaces.
    pub secondary_motion: bool,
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
            schedule: PathSchedule::default(),
            cache: super::RadianceCache::Native,
            restir_pt: None,
            caustic_splitting: false,
            photon_radius: 0.,
            vertex_merging: false,
            caustic_branches: 2,
            split_signals: false,
            secondary_motion: true,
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
        self.render_with_filter(scene, primary, lights, settings, None)
    }
    pub(in crate::native::scene3d) fn render_with_filter(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        settings: TransportSettings,
        filter: Option<super::FilterInputs<'_>>,
    ) -> Result<NativeSubmission> {
        self.core.schedule = self.schedule;
        self.core.joint_mis = self.joint_mis;
        self.guides = None;
        let frame_seeds = if settings.mode == TransportMode::Reference {
            None
        } else {
            self.cache.frame_seeds(primary.extent().1)?
        };
        if let Some(pt) = self.restir_pt {
            pt.validate()?;
            if settings.mode != TransportMode::Path
                || !matches!(
                    self.schedule,
                    PathSchedule::Local | PathSchedule::Megakernel
                )
                || settings.rays.samples != 1
                || self.sampling != PathSampling::Stratified
                || !self.joint_mis
                || self.caustic_splitting
                || self.path_guiding
                || self.vertex_merging
                || self.photon_radius > 0.
                || frame_seeds.is_some()
            {
                return Err(invalid(
                    "ReSTIR PT requires one stratified, uncached Path sample with joint MIS",
                ));
            }
        }
        self.core.restir_pt = self.restir_pt;
        if frame_seeds.is_some()
            && (settings.mode != TransportMode::Path
                || self.schedule != super::PathSchedule::Local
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
        self.core.split = self.split_signals && settings.mode != TransportMode::Reference;
        self.core.guiding = self.path_guiding && settings.mode != TransportMode::Reference;
        self.core.optical = self.core.split && self.secondary_motion;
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
                settings,
                frame_seeds,
                raster: None,
                filter,
            },
        )?;
        if settings.mode == TransportMode::Hybrid || self.core.split {
            self.guides = Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
        }
        Ok(job)
    }
    /// Use an engine-supplied four-plane RGBA32F visibility atlas in the
    /// `GpuVisibility::hits` layout. The caller owns the matching camera, TLAS
    /// slot/primitive IDs and perspective-correct barycentrics.
    /// # Errors
    /// Rejects a non-Hybrid configuration or incompatible visibility.
    pub fn render_raster(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        hits: &NativeTexture,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        if self.restir_pt.is_some() {
            return Err(invalid("ReSTIR PT requires Path transport"));
        }
        self.core.restir_pt = None;
        if self.cache.frame_seeds(primary.extent().1)?.is_some() {
            return Err(invalid("frame cache requires Path transport"));
        }
        if settings.mode != TransportMode::Hybrid
            || hits.size() != primary.hits().size()
            || hits.format != primary.hits().format
            || hits.array
            || !hits.context.shares_device(&primary.hits().context)
        {
            return Err(invalid("invalid external visibility for hybrid transport"));
        }
        self.core.schedule = self.schedule;
        self.core.joint_mis = self.joint_mis;
        self.core.split = false;
        self.core.guiding = false;
        self.core.optical = false;
        self.core.vertex_merging = self.vertex_merging;
        self.core.photon_radius = self.photon_radius;
        self.core.caustics = if self.caustic_splitting {
            self.caustic_branches
        } else {
            1
        };
        self.guides = None;
        self.core.sampling = self.sampling;
        self.core.adaptive_target_error = self.adaptive_target_error;
        self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                settings,
                frame_seeds: None,
                raster: Some(hits),
                filter: None,
            },
        )
    }
    /// Log luminance mean, temporal variance, effective age and number of
    /// paths allocated before optional caustic splitting. Only when
    /// adaptive allocation is active (3+ SPP with a positive target).
    #[must_use]
    pub fn allocation_history(&self) -> Option<&NativeTexture> {
        self.core.output()?;
        Some(&self.core.adaptive.as_ref()?.moments.samples[0])
    }
    /// Select independent paths or a same-frame spatial cache.
    pub const fn set_cache(&mut self, cache: super::RadianceCache) {
        self.cache = cache;
    }
    pub(in crate::native::scene3d) const fn set_lighting_options(
        &mut self,
        deferred: bool,
        denoise: [f32; 3],
        roulette_scale: Option<f32>,
    ) {
        self.core.deferred_direct = deferred;
        self.core.indirect_denoise = denoise;
        self.core.roulette_scale = roulette_scale;
    }
    pub(in crate::native::scene3d) fn set_distance_guides(
        &mut self,
        targets: Option<[NativeTexture; 3]>,
        separate_sunlight: bool,
    ) {
        self.core.separate_sunlight = separate_sunlight;
        self.core.shared_guides = targets;
        self.core.distance_guides = true;
    }
    pub(in crate::native::scene3d) const fn set_hybrid_film(&mut self, shift: Option<[f32; 2]>) {
        self.core.hybrid_film = shift;
    }
    pub(in crate::native::scene3d) const fn has_coverage(&self) -> bool {
        self.core.hybrid_film.is_some() && self.core.split
    }
    pub(in crate::native::scene3d) fn accumulation_bytes(&self) -> u64 {
        self.core.accumulation_bytes()
    }
    /// Consecutive frames with a previous bank available to the resampler.
    /// Zero after a reset, None without temporal reuse. Per-pixel validity is checked on GPU.
    #[must_use]
    pub fn restir_history_index(&self) -> Option<u32> {
        self.core.restir_history_index()
    }
    /// Schedule used for the most recently published radiance image.
    #[must_use]
    pub fn active_schedule(&self) -> Option<PathSchedule> {
        self.core.active_schedule()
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
            secondary: self.optical_motion(),
            radiance: self.output()?,
            visibility: primary.hits(),
            materials: primary.current_materials()?,
        })
    }
    fn matches_primary(&self, primary: &GpuVisibility) -> bool {
        self.guides.as_ref().is_some_and(|(stream, serial)| {
            stream.ptr_eq(&std::rc::Rc::downgrade(&primary.stream)) && *serial == primary.serial
        })
    }
    /// The lighting kernel has already decoded the primary material for
    /// these guides. The SDKs never consume the optional material atlas.
    pub(super) fn matching_split(&self, primary: &GpuVisibility) -> Result<&NativeTexture> {
        if !self.matches_primary(primary) {
            return Err(invalid("stale primary guides"));
        }
        self.core
            .guides()
            .ok_or_else(|| invalid("split path signals required"))
    }
    pub(super) fn direct_filter(&self, primary: &GpuVisibility) -> Option<super::RayFilter> {
        self.matches_primary(primary)
            .then(|| self.core.direct_filter())
            .flatten()
    }
    pub(super) fn has_daylight(&self) -> bool {
        self.core.has_daylight()
    }
    pub(super) fn optical_motion(&self) -> Option<&NativeTexture> {
        self.core.secondary.as_ref().map(|x| &x[0])
    }
}
